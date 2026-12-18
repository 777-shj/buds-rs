//! 系统托盘：常驻图标 + 菜单（显示主窗口 / 切换降噪 / 退出）。
//!
//! 关键点：`TrayIconBuilder::build()` 内部会 `RegisterClassW` + `CreateWindowExW`
//! + `Shell_NotifyIconW(NIM_ADD)`，因此**必须在跑消息循环的线程上调用**。
//! eframe 的 `update()` 不在消息循环里，直接调用会报 `os error 5`。
//! 所以这里起一个专属线程：在该线程创建托盘并一直持有它（`TrayIcon` 非 Send，
//! 不能跨线程传回），主线程只拿一个不透明句柄。

use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::TrayIconBuilder;

use crate::Cmd;

/// 托盘对"窗口"的控制指令（与蓝牙指令分开，避免 UI 和 worker 争抢同一个 Receiver）。
#[derive(Debug, Clone, Copy)]
pub enum WindowCmd {
    Show,
    Quit,
}

/// 托盘请求句柄。只保存线程句柄；托盘本体活在该线程里。
pub struct Tray {
    _thread: JoinHandle<()>,
}

impl Tray {
    /// 创建托盘。托盘本体在独立线程里创建（那里有消息循环）。
    /// 成功返回 Some；创建失败（如 5 秒内线程没报告就绪）返回 None。
    pub fn new(tx: Sender<Cmd>, window_tx: Sender<WindowCmd>) -> Option<Self> {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();

        let handle = std::thread::Builder::new()
            .name("buds-tray".into())
            .spawn(move || {
                let icon = create_icon();
                let menu = Menu::new();
                let show = MenuItem::new("显示窗口", true, None);
                let noise_off = MenuItem::new("关闭降噪", true, None);
                let noise_anc = MenuItem::new("开启降噪", true, None);
                let noise_trans = MenuItem::new("通透模式", true, None);
                let quit = MenuItem::new("退出", true, None);
                if menu
                    .append_items(&[
                        &show,
                        &PredefinedMenuItem::separator(),
                        &noise_anc,
                        &noise_trans,
                        &noise_off,
                        &PredefinedMenuItem::separator(),
                        &quit,
                    ])
                    .is_err()
                {
                    let _ = ready_tx.send(Err("构建菜单失败".into()));
                    return;
                }

                let _tray = match TrayIconBuilder::new()
                    .with_menu(Box::new(menu))
                    .with_tooltip("Redmi Buds 6 青春版")
                    .with_icon(icon)
                    .build()
                {
                    Ok(t) => t,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("{e}")));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(()));
                eprintln!("[tray] 创建成功");

                // 事件循环：每 100ms 醒来处理 tray 事件并泵窗口消息
                let show_id = show.id().clone();
                let anc_id = noise_anc.id().clone();
                let trans_id = noise_trans.id().clone();
                let off_id = noise_off.id().clone();
                let quit_id = quit.id().clone();

                loop {
                    if let Ok(event) = MenuEvent::receiver().try_recv() {
                        if event.id == show_id {
                            let _ = window_tx.send(WindowCmd::Show);
                        } else if event.id == anc_id {
                            set_noise(&tx, 1);
                        } else if event.id == trans_id {
                            set_noise(&tx, 2);
                        } else if event.id == off_id {
                            set_noise(&tx, 0);
                        } else if event.id == quit_id {
                            let _ = window_tx.send(WindowCmd::Quit);
                            break;
                        }
                    }
                    pump_messages();
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            })
            .ok()?;

        match ready_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(())) => Some(Self { _thread: handle }),
            Ok(Err(e)) => {
                eprintln!("[tray] 创建失败: {e}");
                None
            }
            Err(_) => {
                eprintln!("[tray] 等待创建超时");
                None
            }
        }
    }
}

fn set_noise(tx: &Sender<Cmd>, mode: u8) {
    if let Some(m) = crate::protocol::NoiseMode::from_u8(mode) {
        let _ = tx.send(Cmd::SetNoise(m));
    }
}

/// 只在当前线程泵非阻塞消息；托盘线程用它保证隐藏窗口能收到回调。
fn pump_messages() {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// 托盘图标：AI 生成的蓝色耳机（透明背景 PNG → 32×32 RGBA，已嵌入）。
fn create_icon() -> tray_icon::Icon {
    match tray_icon::Icon::from_rgba(crate::mask::TRAY_RGBA.to_vec(), 32, 32) {
        Ok(i) => i,
        Err(_) => tray_icon::Icon::from_rgba(vec![0; 32 * 32 * 4], 32, 32).unwrap(),
    }
}

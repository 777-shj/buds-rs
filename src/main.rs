#![windows_subsystem = "windows"]
//! Redmi Buds 6 青春版 桌面控制 — Rust 版。
//!
//! 界面是「纸与墨」双主题（见 `ui.rs`），耳机/充电盒的轮廓来自 AI 生成的
//! 剪影蒙版（`mask.rs`），液位与高光由 `art.rs` 现场渲染。
//!
//! 电量真源：身份响应 op 0x02 的 TLV attr 0x07（MULT_BATTERY），最高位 = 充电中。

mod art;
mod autostart;
mod bt;
mod discovery;
mod mask;
mod protocol;
mod tray;
mod ui;

use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::Duration;

use egui::{Align2, Color32, Pos2, Rect, Vec2};

use protocol::{Battery, NoiseMode};
use ui::{Icon, Palette, Theme};

/// 后台线程 → UI 的消息。
#[derive(Debug, Clone)]
enum Msg {
    Connected { channel: u8, name: String },
    Disconnected(String),
    Battery(Battery),
    Noise(NoiseMode),
    Error(String),
    Log(String),
}

/// 后台蓝牙工作线程的指令。
#[derive(Debug, Clone)]
enum Cmd {
    Connect,
    SetNoise(NoiseMode),
    Refresh,
}

// ── 动画辅助 ────────────────────────────────────────────────────────────

/// 指数趋近：每帧向目标靠拢 `rate`（0..1），帧率无关用 `dt` 修正。
fn ease(current: f32, target: f32, dt: f32, speed: f32) -> f32 {
    let k = 1.0 - (-speed * dt).exp();
    current + (target - current) * k
}

fn approach(current: f32, target: f32, dt: f32, speed: f32) -> f32 {
    let next = ease(current, target, dt, speed);
    if (next - target).abs() < 0.002 {
        target
    } else {
        next
    }
}

// ── 液体电量纹理缓存 ────────────────────────────────────────────────────

/// 纹理内容没变就复用，避免每帧重跑 SDF。
#[derive(Clone, Copy, PartialEq)]
struct TexKey {
    theme: u8,
    /// 液位，量化到 1/400。
    level: u16,
    charging: bool,
    /// 波相位，量化到 0.05 rad。
    phase: i32,
    /// 液体色档：0 未知 / 1 正常 / 2 偏低 / 3 告急。
    tone: u8,
    /// 纹理像素高。
    h_px: u32,
}

struct VesselTex {
    key: TexKey,
    handle: egui::TextureHandle,
}

/// 渲染（或复用）一只容器的液体电量纹理。
///
/// 返回 (纹理 id, 像素宽, 像素高)。`level` 是**动画后的**液位，
/// 颜色档位按**目标**电量取 —— 液位缓动、色调即时，两者解耦。
#[allow(clippy::too_many_arguments)]
fn vessel_texture(
    ctx: &egui::Context,
    slot: &mut Option<VesselTex>,
    kind: art::Vessel,
    h_px: u32,
    level: f32,
    phase: f32,
    charging: bool,
    pct: Option<u8>,
    theme: Theme,
    p: &Palette,
) -> (egui::TextureId, u32, u32) {
    let tone = match pct {
        None => 0,
        Some(v) if v <= 15 => 3,
        Some(v) if v <= 35 => 2,
        Some(_) => 1,
    };
    let key = TexKey {
        theme: match theme {
            Theme::Light => 0,
            Theme::Dark => 1,
        },
        level: (level.clamp(0.0, 1.0) * 400.0).round() as u16,
        charging,
        // 不充电时波面静止（相位固定 0），避免无谓重绘
        phase: if charging {
            (phase * 20.0).round() as i32
        } else {
            0
        },
        tone,
        h_px,
    };

    let needs_new = match slot {
        Some(t) => t.key != key,
        None => true,
    };
    if needs_new {
        let st = art::LiquidStyle {
            glass: p.liquid.glass,
            outline: p.liquid.outline,
            liquid: p.liquid_fill(pct),
            surface: p.liquid.surface,
            spec: p.liquid.spec,
            accent: p.liquid.accent,
        };
        let (bytes, w, h) = art::render_vessel_masked(kind, h_px, level, key.phase as f32 / 20.0, charging, &st);
        let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &bytes);
        match slot {
            Some(t) => t.handle.set(image, egui::TextureOptions::LINEAR),
            None => {
                let name = format!("vessel-{:?}-{:p}", kind, slot as *const _);
                *slot = Some(VesselTex {
                    key,
                    handle: ctx.load_texture(name, image, egui::TextureOptions::LINEAR),
                });
            }
        }
        if let Some(t) = slot.as_mut() {
            t.key = key;
        }
    }

    let t = slot.as_ref().expect("上面已保证 slot 有值");
    let aspect = art::vessel_aspect(kind);
    (t.handle.id(), (h_px as f32 * aspect).round() as u32, h_px)
}

// ── App ─────────────────────────────────────────────────────────────────

struct App {
    theme: Theme,
    style_applied: Option<Theme>,
    // 连接状态
    connected: bool,
    device_name: String,
    channel: u8,
    // 数据
    battery: Battery,
    /// 设备读回的降噪模式（唯一可信来源）。
    noise_confirmed: Option<NoiseMode>,
    /// 滑块当前显示的目标（点击后立刻跟手，等读回再核对）。
    noise_target: Option<NoiseMode>,
    /// 已发出切换指令、还没等到读回。
    noise_pending: bool,
    noise_error: Option<String>,
    last_error: Option<String>,
    logs: Vec<String>,
    logs_open: bool,
    /// 开机自启开关状态（以注册表实际内容为准，每次切换后刷新）。
    autostart_on: bool,
    autostart_error: Option<String>,
    // 动画
    /// 三个容器的动画液位 0..1（左 / 右 / 盒）。
    level: [f32; 3],
    /// 分段控件滑块位置（0..2 的浮点）。
    seg_pos: f32,
    /// 液面波相位。
    phase: f32,
    /// 主题切换的淡入进度（0=旧主题, 1=新主题）。
    tex: [Option<VesselTex>; 3],
    // 通信
    tx: Sender<Cmd>,
    rx: Receiver<Msg>,
    // 托盘（首次 update 时创建；None 表示创建失败，不影响主功能）
    tray: Option<tray::Tray>,
    // 托盘窗口指令（UI 线程独占）
    window_rx: Receiver<tray::WindowCmd>,
    // 创建托盘时用的两个 sender（克隆自 main）
    tray_cmd_tx: Sender<Cmd>,
    tray_window_tx: Sender<tray::WindowCmd>,
}

impl App {
    fn new(
        tx: Sender<Cmd>,
        rx: Receiver<Msg>,
        window_rx: Receiver<tray::WindowCmd>,
        tray_cmd_tx: Sender<Cmd>,
        tray_window_tx: Sender<tray::WindowCmd>,
        theme: Theme,
    ) -> Self {
        Self {
            theme,
            style_applied: None,
            connected: false,
            device_name: String::new(),
            channel: 0,
            battery: Battery::default(),
            noise_confirmed: None,
            noise_target: None,
            noise_pending: false,
            noise_error: None,
            last_error: None,
            logs: Vec::new(),
            logs_open: false,
            autostart_on: autostart::is_enabled(),
            autostart_error: None,
            level: [0.0; 3],
            seg_pos: 0.0,
            phase: 0.0,
            tex: [None, None, None],
            tx,
            rx,
            tray: None,
            window_rx,
            tray_cmd_tx,
            tray_window_tx,
        }
    }

    fn drain_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Connected { channel, name } => {
                    self.connected = true;
                    self.channel = channel;
                    self.device_name = name;
                    self.last_error = None;
                    self.logs.push(format!("已连接 · 通道 {channel}"));
                }
                Msg::Disconnected(reason) => {
                    self.connected = false;
                    self.battery = Battery::default();
                    self.noise_confirmed = None;
                    self.noise_target = None;
                    self.noise_pending = false;
                    self.logs.push(format!("断开：{reason}"));
                }
                Msg::Battery(b) => {
                    self.battery = b;
                }
                Msg::Noise(m) => {
                    // 读回是唯一可信来源：与请求不符就以读回为准并报错。
                    self.noise_confirmed = Some(m);
                    if self.noise_pending {
                        self.noise_pending = false;
                        if self.noise_target != Some(m) {
                            let asked = self
                                .noise_target
                                .map(|t| t.label())
                                .unwrap_or("—");
                            self.noise_error = Some(format!(
                                "请求「{asked}」，设备实际为「{}」",
                                m.label()
                            ));
                            self.logs.push(format!(
                                "降噪切换未生效：请求 {asked} / 实际 {}",
                                m.label()
                            ));
                        } else {
                            self.noise_error = None;
                        }
                    }
                    self.noise_target = Some(m);
                }
                Msg::Error(e) => {
                    self.last_error = Some(e.clone());
                    self.logs.push(format!("错误：{e}"));
                }
                Msg::Log(l) => self.logs.push(l),
            }
        }
        // 日志上限，防止无限增长
        if self.logs.len() > 200 {
            let drop = self.logs.len() - 200;
            self.logs.drain(..drop);
        }
    }

    /// 推进动画。返回是否还有动画在跑（需要继续请求重绘）。
    fn animate(&mut self, ctx: &egui::Context) -> bool {
        let dt = ctx.input(|i| i.stable_dt.min(0.1));

        let targets = [
            self.battery.left.map(|v| v as f32 / 100.0).unwrap_or(0.0),
            self.battery.right.map(|v| v as f32 / 100.0).unwrap_or(0.0),
            self.battery.case.map(|v| v as f32 / 100.0).unwrap_or(0.0),
        ];
        let mut moving = false;
        for i in 0..3 {
            let next = approach(self.level[i], targets[i], dt, 5.5);
            if next != self.level[i] {
                self.level[i] = next;
                moving = true;
            }
        }

        // 滑块：目标是 noise_target 的下标；未知时停在 0
        let seg_target = self
            .noise_target
            .map(|m| match m {
                NoiseMode::Off => 0.0,
                NoiseMode::Anc => 1.0,
                NoiseMode::Transparency => 2.0,
            })
            .unwrap_or(0.0);
        let next_seg = approach(self.seg_pos, seg_target, dt, 16.0);
        if next_seg != self.seg_pos {
            self.seg_pos = next_seg;
            moving = true;
        }

        // 充电时波面流动
        let any_charging = self.battery.left_charging
            || self.battery.right_charging
            || self.battery.case_charging;
        if any_charging {
            self.phase = (self.phase + dt * 1.9) % std::f32::consts::TAU;
            moving = true;
        }

        moving
    }

    fn header(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                let name = if self.device_name.is_empty() {
                    "Redmi Buds 6 青春版"
                } else {
                    &self.device_name
                };
                ui.painter().text(
                    ui.cursor().min,
                    Align2::LEFT_TOP,
                    name,
                    ui::font_ui(17.0),
                    p.text,
                );
                ui.add_space(24.0);
                ui::status_pill(
                    ui,
                    &if self.connected {
                        format!("已连接 · 通道 {}", self.channel)
                    } else {
                        "未连接".to_string()
                    },
                    if self.connected { p.ok } else { p.faint },
                    p,
                );
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                let icon = if self.theme == Theme::Light {
                    Icon::Moon
                } else {
                    Icon::Sun
                };
                if ui::icon_button(ui, icon, p, 36.0).on_hover_text("切换主题").clicked() {
                    self.theme = self.theme.toggled();
                }
            });
        });
    }

    fn battery_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, p: &Palette) {
        let avail = ui.available_width();
        let pad = 18.0;
        let header_h = 26.0;
        let vessel_h = 112.0;
        let case_h = 86.0;
        let name_h = 18.0;
        let pct_h = 30.0;
        let charge_h = 18.0;
        let card_h = pad * 2.0 + header_h + vessel_h + 8.0 + name_h + pct_h + charge_h;

        let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, card_h), egui::Sense::hover());
        ui::card(ui.painter(), rect, p, 18.0);
        let inner = rect.shrink(pad);

        // 标题行
        let painter = ui.painter().clone();
        painter.text(
            inner.left_top(),
            Align2::LEFT_TOP,
            "电量",
            ui::font_ui(13.0),
            p.muted,
        );
        let r = Rect::from_min_size(
            Pos2::new(inner.right() - 30.0, inner.top() - 5.0),
            Vec2::splat(30.0),
        );
        let resp = ui.interact(r, egui::Id::new("refresh-btn"), egui::Sense::click());
        let c = r.center();
        let icon_col = if resp.hovered() { p.accent } else { p.muted };
        if resp.hovered() {
            painter.circle_filled(c, 15.0, p.accent_soft);
        }
        ui::draw_icon(&painter, Icon::Refresh, c, 7.5, icon_col, egui::Stroke::new(1.6, icon_col));
        if resp.clicked() {
            let _ = self.tx.send(Cmd::Refresh);
        }

        // 三个容器：左耳 / 右耳 / 充电盒（宽高比来自 AI 蒙版的实际尺寸）
        let bud_w = vessel_h * art::vessel_aspect(art::Vessel::LeftBud);
        let case_w = case_h * art::vessel_aspect(art::Vessel::Case);
        let gap = (inner.width() - bud_w * 2.0 - case_w) / 2.0;
        let top = inner.top() + header_h;
        let xs = [
            inner.left(),
            inner.left() + bud_w + gap,
            inner.left() + bud_w * 2.0 + gap * 2.0,
        ];
        let heights = [vessel_h, vessel_h, case_h];
        let widths = [bud_w, bud_w, case_w];
        let kinds = [art::Vessel::LeftBud, art::Vessel::RightBud, art::Vessel::Case];
        let names = ["左耳", "右耳", "充电盒"];
        let pcts = [self.battery.left, self.battery.right, self.battery.case];
        let charging = [
            self.battery.left_charging,
            self.battery.right_charging,
            self.battery.case_charging,
        ];

        let ppp = ctx.pixels_per_point().clamp(1.0, 3.0);
        let row_bottom = top + vessel_h;

        for i in 0..3 {
            let h_px = ((heights[i] * ppp).round() as u32).clamp(24, 400);
            let (tex_id, _w, _h) = vessel_texture(
                ctx,
                &mut self.tex[i],
                kinds[i],
                h_px,
                self.level[i],
                self.phase,
                charging[i],
                pcts[i],
                self.theme,
                p,
            );
            let vrect = Rect::from_min_size(
                Pos2::new(xs[i], row_bottom - heights[i]),
                Vec2::new(widths[i], heights[i]),
            );
            painter.image(
                tex_id,
                vrect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );

            // ⚡ 充电徽标：容器右上角的强调色圆 + 闪电
            if charging[i] {
                let bc = Pos2::new(vrect.right() - 6.0, vrect.top() + 10.0);
                painter.circle_filled(bc, 11.5, p.surface);
                painter.circle_filled(bc, 10.0, p.accent);
                ui::draw_icon(
                    &painter,
                    Icon::Bolt,
                    bc,
                    7.0,
                    p.on_accent,
                    egui::Stroke::new(1.0, p.on_accent),
                );
            }

            // 名称
            let cx = xs[i] + widths[i] * 0.5;
            painter.text(
                Pos2::new(cx, row_bottom + 8.0),
                Align2::CENTER_TOP,
                names[i],
                ui::font_ui(12.0),
                p.muted,
            );

            // 百分比（大号数字）+ 充电时旁边跟一个闪电
            let pct_text = match pcts[i] {
                Some(v) => format!("{v}"),
                None => "--".to_string(),
            };
            let num_col = p.battery_color(pcts[i]);
            let font = ui::font_num(23.0);
            let galley = painter.layout_no_wrap(pct_text.clone(), font, num_col);
            let unit = painter.layout_no_wrap("%".to_owned(), ui::font_num(12.0), p.muted);
            let total_w = if pcts[i].is_some() {
                galley.size().x + 1.0 + unit.size().x
            } else {
                galley.size().x
            };
            let pct_y = row_bottom + 8.0 + name_h;
            let mut x = cx - total_w * 0.5;
            painter.galley(Pos2::new(x, pct_y), galley, num_col);
            if pcts[i].is_some() {
                x += total_w - unit.size().x;
                painter.galley(Pos2::new(x, pct_y + 10.0), unit, p.muted);
            }

            // 充电文案
            let line_y = pct_y + pct_h;
            if charging[i] {
                painter.text(
                    Pos2::new(cx, line_y),
                    Align2::CENTER_TOP,
                    "充电中",
                    ui::font_ui(11.0),
                    p.accent,
                );
            } else if let Some(v) = pcts[i] {
                let (txt, col) = if v <= 15 {
                    ("电量告急", p.danger)
                } else if v <= 35 {
                    ("电量偏低", p.warn)
                } else {
                    ("", p.muted)
                };
                if !txt.is_empty() {
                    painter.text(
                        Pos2::new(cx, line_y),
                        Align2::CENTER_TOP,
                        txt,
                        ui::font_ui(11.0),
                        col,
                    );
                }
            }
        }
    }

    fn noise_card(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let avail = ui.available_width();
        let pad = 18.0;
        let card_h = pad * 2.0 + 20.0 + 12.0 + 38.0 + 10.0 + 18.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, card_h), egui::Sense::hover());
        ui::card(ui.painter(), rect, p, 18.0);
        let inner = rect.shrink(pad);
        let painter = ui.painter().clone();

        painter.text(
            inner.left_top(),
            Align2::LEFT_TOP,
            "降噪模式",
            ui::font_ui(13.0),
            p.muted,
        );

        // 分段控件（点击立刻跟手，读回再核对）
        let seg_top = inner.top() + 20.0 + 12.0;
        let seg_rect = Rect::from_min_size(
            Pos2::new(inner.left(), seg_top),
            Vec2::new(inner.width(), 38.0),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(seg_rect));
        let items = ["关闭", "降噪", "通透"];
        let clicked = ui::segmented(&mut child, &items, self.seg_pos, p, self.connected);
        if let Some(i) = clicked {
            let mode = match i {
                0 => NoiseMode::Off,
                1 => NoiseMode::Anc,
                _ => NoiseMode::Transparency,
            };
            if mode != self.noise_target.unwrap_or(mode) || !self.noise_pending {
                self.noise_target = Some(mode);
                self.noise_pending = true;
                self.noise_error = None;
                let _ = self.tx.send(Cmd::SetNoise(mode));
            }
        }

        // 状态行：已确认 / 切换中 / 失败
        let line_y = seg_top + 38.0 + 10.0;
        let (icon, text, col) = if !self.connected {
            (None, "未连接，无法切换".to_string(), p.faint)
        } else if let Some(err) = &self.noise_error {
            (None, err.clone(), p.danger)
        } else if self.noise_pending {
            (None, "正在切换…".to_string(), p.muted)
        } else if let Some(m) = self.noise_confirmed {
            (Some(Icon::Check), format!("已确认 · {}", m.label()), p.ok)
        } else {
            (None, "等待设备响应".to_string(), p.faint)
        };
        let mut x = inner.left();
        if let Some(ic) = icon {
            ui::inline_icon(&painter, ic, Pos2::new(x + 6.0, line_y + 8.0), 6.5, col);
            x += 17.0;
        }
        painter.text(
            Pos2::new(x, line_y),
            Align2::LEFT_TOP,
            text,
            ui::font_ui(11.5),
            col,
        );
    }

    /// 开机自启开关：一行「开机自启」+ 右侧滑动开关。
    fn autostart_row(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let avail = ui.available_width();
        let h = 40.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, h), egui::Sense::hover());
        ui::card(ui.painter(), rect, p, 14.0);
        let painter = ui.painter().clone();
        let inner = rect.shrink2(Vec2::new(14.0, 0.0));

        // 左侧标题 + 说明
        painter.text(
            Pos2::new(inner.left(), rect.center().y - 9.0),
            Align2::LEFT_CENTER,
            "开机自启",
            ui::font_ui(13.0),
            p.text,
        );
        painter.text(
            Pos2::new(inner.left(), rect.center().y + 10.0),
            Align2::LEFT_CENTER,
            "开机时自动在托盘运行",
            ui::font_ui(10.5),
            p.muted,
        );

        // 右侧滑动开关（自定义绘制）
        let sw_w = 40.0;
        let sw_h = 22.0;
        let sw_rect = Rect::from_min_size(
            Pos2::new(inner.right() - sw_w, rect.center().y - sw_h * 0.5),
            Vec2::new(sw_w, sw_h),
        );
        let resp = ui.interact(sw_rect.expand(6.0), egui::Id::new("autostart-switch"), egui::Sense::click());
        let on = self.autostart_on;
        let track_col = if on { p.accent } else { p.faint };
        painter.rect_filled(sw_rect, sw_h * 0.5, track_col);
        // 滑块圆点
        let knob_r = sw_h * 0.5 - 2.0;
        let knob_cx = if on { sw_rect.right() - sw_h * 0.5 } else { sw_rect.left() + sw_h * 0.5 };
        let knob_c = Pos2::new(knob_cx, sw_rect.center().y);
        painter.circle_filled(knob_c, knob_r, Color32::WHITE);
        if resp.hovered() {
            painter.rect_stroke(sw_rect.expand(2.0), sw_h * 0.5 + 2.0, egui::Stroke::new(1.0, p.accent.gamma_multiply(0.5)));
        }
        if resp.clicked() {
            let result = if on { autostart::disable() } else { autostart::enable() };
            match result {
                Ok(()) => {
                    self.autostart_on = autostart::is_enabled();
                    self.autostart_error = None;
                    self.logs.push(format!("开机自启已{}", if self.autostart_on { "开启" } else { "关闭" }));
                }
                Err(e) => {
                    self.autostart_error = Some(e.clone());
                    self.logs.push(format!("开机自启设置失败：{e}"));
                }
            }
        }
    }

    fn log_section(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let avail = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail, 26.0), egui::Sense::click());
        let painter = ui.painter().clone();
        let col = if resp.hovered() { p.text } else { p.muted };
        ui::inline_icon(
            &painter,
            if self.logs_open {
                Icon::ChevronUp
            } else {
                Icon::ChevronDown
            },
            Pos2::new(rect.left() + 7.0, rect.center().y),
            5.5,
            col,
        );
        painter.text(
            Pos2::new(rect.left() + 20.0, rect.center().y),
            Align2::LEFT_CENTER,
            format!("日志 · {} 条", self.logs.len()),
            ui::font_ui(11.5),
            col,
        );
        if resp.clicked() {
            self.logs_open = !self.logs_open;
        }

        if self.logs_open {
            let h = ui.available_height().min(150.0).max(60.0);
            let (box_rect, _) = ui.allocate_exact_size(Vec2::new(avail, h), egui::Sense::hover());
            ui::well(ui.painter(), box_rect, p, 12.0);
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(box_rect.shrink(10.0))
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(&mut child, |ui| {
                    for line in &self.logs {
                        ui.label(
                            egui::RichText::new(line)
                                .font(ui::font_ui(11.0))
                                .color(p.muted),
                        );
                    }
                });
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 托盘依赖窗口消息泵，必须在第一帧之后创建
        if self.tray.is_none() {
            self.tray = tray::Tray::new(self.tray_cmd_tx.clone(), self.tray_window_tx.clone());
        }
        // 处理托盘发来的窗口控制
        while let Ok(w) = self.window_rx.try_recv() {
            match w {
                tray::WindowCmd::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                tray::WindowCmd::Quit => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        self.drain_messages();

        let animating = self.animate(ctx);
        if animating {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else if !self.connected {
            ctx.request_repaint_after(Duration::from_secs(3));
        } else {
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        if self.style_applied != Some(self.theme) {
            ui::apply_style(ctx, self.theme);
            self.style_applied = Some(self.theme);
        }
        let p = ui::palette(self.theme);

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(p.bg))
            .show(ctx, |ui| {
                ui.add_space(2.0);
                self.header(ui, &p);
                ui.add_space(16.0);
                self.battery_card(ui, ctx, &p);
                ui.add_space(14.0);
                self.noise_card(ui, &p);
                ui.add_space(12.0);
                self.autostart_row(ui, &p);
                ui.add_space(8.0);

                if let Some(err) = self.last_error.clone() {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("错误：{err}"))
                                .font(ui::font_ui(11.5))
                                .color(p.danger),
                        );
                    });
                    ui.add_space(6.0);
                }

                self.log_section(ui, &p);
            });
    }
}

/// 演示模式：不连耳机，注入假数据，方便把每个界面状态截图验收。
///
/// `--demo` 等价于 `--demo=charge`。
fn spawn_demo(name: &str, tx: Sender<Msg>) {
    let name = name.to_string();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(350));
        match name.as_str() {
            "off" => {
                let _ = tx.send(Msg::Disconnected("演示：未连接".into()));
                return;
            }
            _ => {}
        }
        let _ = tx.send(Msg::Connected {
            channel: 29,
            name: "Redmi Buds 6 青春版".into(),
        });
        let bat = match name.as_str() {
            "low" => Battery {
                left: Some(12),
                right: Some(8),
                case: Some(30),
                left_charging: false,
                right_charging: false,
                case_charging: false,
            },
            "mixed" => Battery {
                left: Some(100),
                right: Some(45),
                case: Some(0),
                left_charging: true,
                right_charging: false,
                case_charging: false,
            },
            "full" => Battery {
                left: Some(88),
                right: Some(91),
                case: Some(100),
                left_charging: false,
                right_charging: false,
                case_charging: true,
            },
            _ => Battery {
                left: Some(100),
                right: Some(100),
                case: Some(64),
                left_charging: true,
                right_charging: true,
                case_charging: false,
            },
        };
        let _ = tx.send(Msg::Battery(bat));
        let noise = match name.as_str() {
            "low" => NoiseMode::Anc,
            "mixed" => NoiseMode::Off,
            _ => NoiseMode::Transparency,
        };
        let _ = tx.send(Msg::Noise(noise));
        let _ = tx.send(Msg::Log("演示模式：数据为假，仅用于界面验收".into()));
        if name == "err" {
            let _ = tx.send(Msg::Error("演示：模拟的连接错误".into()));
        }
    });
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let demo = args
        .iter()
        .find_map(|a| a.strip_prefix("--demo=").map(str::to_owned))
        .or_else(|| args.iter().any(|a| a == "--demo").then(|| "charge".to_owned()));
    let theme = if args.iter().any(|a| a == "--dark" || a == "--theme=dark") {
        Theme::Dark
    } else {
        Theme::Light
    };

    let (cmd_tx, cmd_rx) = channel::<Cmd>();
    let (msg_tx, msg_rx) = channel::<Msg>();
    let (window_tx, window_rx) = channel::<tray::WindowCmd>();

    let tray_cmd_tx = cmd_tx.clone();
    let tray_window_tx = window_tx.clone();

    if let Some(name) = &demo {
        eprintln!("[demo] 演示模式：{name}（不连接真实设备）");
        spawn_demo(name, msg_tx.clone());
    } else {
        // 后台蓝牙线程
        let worker = Worker::new(cmd_rx, msg_tx);
        thread::spawn(move || worker.run());
    }

    // 窗口图标：AI 生成的蓝色耳机透明 PNG（256×256 RGBA 直接嵌入）
    let icon = egui::IconData {
        rgba: mask::ICON_RGBA.to_vec(),
        width: mask::ICON_SIZE,
        height: mask::ICON_SIZE,
    };

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([400.0, 620.0])
            .with_min_inner_size([360.0, 560.0])
            .with_title("Redmi Buds 6 青春版")
            .with_icon(icon),
        ..Default::default()
    };

    eframe::run_native(
        "buds-rs",
        native_options,
        Box::new(move |cc| {
            // ⚠️ 字体必须在第一帧之前装好：`set_fonts` 是延迟生效的（下一帧
            // begin_pass 才装载），在 update() 里装会 panic。
            ui::install_fonts(&cc.egui_ctx);
            ui::apply_style(&cc.egui_ctx, theme);
            Ok(Box::new(App::new(
                cmd_tx,
                msg_rx,
                window_rx,
                tray_cmd_tx,
                tray_window_tx,
                theme,
            )))
        }),
    )
}

/// 后台线程：负责蓝牙连接与协议收发。
struct Worker {
    cmd_rx: Receiver<Cmd>,
    msg_tx: Sender<Msg>,
    conn: Option<bt::Rfcomm>,
    /// 目标耳机 MAC；None 表示尚未发现，连接前会自动枚举。
    mac: Option<u64>,
    counter: u8,
    parser: protocol::StreamParser,
}

impl Worker {
    fn new(cmd_rx: Receiver<Cmd>, msg_tx: Sender<Msg>) -> Self {
        Self {
            cmd_rx,
            msg_tx,
            conn: None,
            mac: None,
            counter: 0x91,
            parser: protocol::StreamParser::new(),
        }
    }

    fn log(&self, s: impl Into<String>) {
        let _ = self.msg_tx.send(Msg::Log(s.into()));
    }

    fn next_counter(&mut self) -> u8 {
        self.counter = self.counter.wrapping_add(1);
        if self.counter == 0 {
            self.counter = 1;
        }
        self.counter
    }

    /// 枚举已连接的蓝牙设备，找出小米耳机并记住 MAC。
    fn discover_mac(&mut self) -> Option<u64> {
        let devices = discovery::list_connected();
        if devices.is_empty() {
            eprintln!("[bt] 未发现任何已连接的蓝牙设备");
            return None;
        }
        for d in &devices {
            eprintln!("[bt] 已连接: {} ({})", d.name, d.mac_string());
        }
        if let Some(d) = devices
            .iter()
            .find(|d| discovery::looks_like_xiaomi_earbuds(&d.name))
        {
            eprintln!("[bt] 按名称匹配到 {}", d.name);
            self.mac = Some(d.address);
            return Some(d.address);
        }
        if devices.len() == 1 {
            let d = &devices[0];
            eprintln!("[bt] 仅一个已连接设备，直接使用 {}", d.name);
            self.mac = Some(d.address);
            return Some(d.address);
        }
        eprintln!("[bt] 有 {} 个已连接设备但都不是耳机", devices.len());
        None
    }

    fn ensure_connected(&mut self) -> bool {
        if self.conn.is_some() {
            return true;
        }
        let mac = match self.mac {
            Some(m) => m,
            None => match self.discover_mac() {
                Some(m) => m,
                None => {
                    let _ = self
                        .msg_tx
                        .send(Msg::Disconnected("未找到已连接的耳机".into()));
                    return false;
                }
            },
        };
        eprintln!("[bt] SDP 查询 mac={:012X} …", mac);
        let sdp = bt::resolve_rfcomm_channel(mac, bt::SERVICE_FD2D);
        match &sdp {
            Ok(Some(ch)) => eprintln!("[bt] SDP 找到通道 {ch}"),
            Ok(None) => eprintln!("[bt] SDP 未找到 FD2D 服务"),
            Err(e) => eprintln!("[bt] SDP 失败: {e}"),
        }
        match sdp {
            Ok(Some(ch)) => match bt::Rfcomm::connect(mac, ch) {
                Ok(c) => {
                    eprintln!("[bt] RFCOMM 已连接 ch={ch}");
                    self.conn = Some(c);
                    let name = discovery::list_connected()
                        .into_iter()
                        .find(|d| d.address == mac)
                        .map(|d| d.name)
                        .unwrap_or_else(|| "Redmi Buds 6 青春版".into());
                    let _ = self.msg_tx.send(Msg::Connected { channel: ch, name });
                    true
                }
                Err(e) => {
                    eprintln!("[bt] RFCOMM 连接失败: {e}");
                    let _ = self.msg_tx.send(Msg::Error(format!("连接失败: {e}")));
                    false
                }
            },
            Ok(None) => {
                let _ = self.msg_tx.send(Msg::Disconnected("未找到 FD2D 服务".into()));
                false
            }
            Err(e) => {
                let _ = self.msg_tx.send(Msg::Disconnected(format!("SDP 失败: {e}")));
                false
            }
        }
    }

    fn read_loop(&mut self) {
        let mut buf = [0u8; 1024];
        loop {
            let recv_result = match &self.conn {
                Some(c) => c.recv(&mut buf),
                None => return,
            };
            match recv_result {
                Ok(0) => {
                    eprintln!("[bt] recv 返回 0（对端关闭）");
                    break;
                }
                Ok(n) => {
                    eprintln!(
                        "[rx] {} 字节: {}",
                        n,
                        buf[..n].iter().map(|b| format!("{b:02x}")).collect::<String>()
                    );
                    let packets = self.parser.feed(&buf[..n]);
                    eprintln!("[parser] 解析出 {} 个包", packets.len());
                    for pkt in packets {
                        self.handle_packet(pkt);
                    }
                }
                // 接收超时（WSAETIMEDOUT=10060，或非阻塞下的 WSAEWOULDBLOCK=10035）：
                // 只是这段时间没有数据，不是断线 —— 继续往下处理指令队列。
                Err(e) if matches!(e.raw_os_error(), Some(10060) | Some(10035)) => {}
                Err(e) => {
                    eprintln!("[bt] recv 错误: {e}");
                    let _ = self.msg_tx.send(Msg::Error(format!("接收失败: {e}")));
                    break;
                }
            }
            // 每轮（收到数据或 recv 超时）都把排队的指令处理掉
            while let Ok(cmd) = self.cmd_rx.try_recv() {
                self.handle_cmd(cmd);
            }
        }
    }

    fn handle_packet(&mut self, pkt: protocol::Packet) {
        eprintln!(
            "[pkt] flags={:02x} op={:02x} payload={}",
            pkt.flags,
            pkt.op,
            pkt.payload.iter().take(24).map(|b| format!("{b:02x}")).collect::<String>()
        );
        if pkt.is_command() {
            return;
        }
        match pkt.op {
            protocol::OP_IDENTITY => {
                // 电量真源：身份响应里的 TLV attr 0x07（MULT_BATTERY）。
                if let Some(b) = protocol::Battery::from_identity(&pkt.payload) {
                    eprintln!(
                        "[pkt] identity 电量 左={:?} 右={:?} 盒={:?} 充电={}/{}/{}",
                        b.left, b.right, b.case, b.left_charging, b.right_charging, b.case_charging
                    );
                    let _ = self.msg_tx.send(Msg::Battery(b));
                }
            }
            protocol::OP_CONFIG_READ => {
                // 只取降噪（config 11）。config 10 的 0707 不是电量，不再当 Battery 用。
                let noise_cfg = protocol::extract_config(&pkt.payload, protocol::CONFIG_NOISE);
                if let Some(data) = noise_cfg {
                    if let Some((m, _lvl)) = protocol::parse_noise(&data) {
                        let _ = self.msg_tx.send(Msg::Noise(m));
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_cmd(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Connect => {
                self.ensure_connected();
            }
            Cmd::Refresh => {
                self.refresh_all();
            }
            Cmd::SetNoise(mode) => {
                let counter = self.next_counter();
                let frame = protocol::build_noise_set(mode, counter);
                let read_counter = self.next_counter();
                let read_frame = protocol::build_noise_read(read_counter);
                if let Some(conn) = &self.conn {
                    if conn.send_all(&frame).is_ok() {
                        self.log(format!("切换到 {}", mode.label()));
                        let _ = conn.send_all(&read_frame);
                    }
                }
            }
        }
    }

    fn refresh_all(&mut self) {
        // 先发身份请求（Python 版实测顺序：身份 → 电量 → 降噪）。
        let identity = protocol::build_identity_read(0x90);
        if let Some(conn) = &self.conn {
            let _ = conn.send_all(&identity);
        }
        thread::sleep(Duration::from_millis(300));

        let c1 = self.next_counter();
        let c2 = self.next_counter();
        if let Some(conn) = &self.conn {
            let bat = protocol::build_battery_read(c1);
            let noi = protocol::build_noise_read(c2);
            let r1 = conn.send_all(&bat);
            let r2 = conn.send_all(&noi);
            eprintln!("[tx] 发送结果 bat={:?} noise={:?}", r1.is_ok(), r2.is_ok());
        }
    }

    fn run(mut self) {
        loop {
            if let Ok(cmd) = self.cmd_rx.try_recv() {
                match cmd {
                    Cmd::Connect => {
                        if self.ensure_connected() {
                            self.refresh_all();
                        }
                    }
                    other => self.handle_cmd(other),
                }
                continue;
            }

            if self.conn.is_none() {
                self.ensure_connected();
                if self.conn.is_some() {
                    self.refresh_all();
                }
                thread::sleep(Duration::from_secs(3));
                continue;
            }

            self.read_loop();
            self.conn = None;
            let _ = self.msg_tx.send(Msg::Disconnected("连接断开".into()));
        }
    }
}

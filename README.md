<div align="center">

# buds-rs

**Redmi Buds 6 青春版（Redmi Buds 6 Lite）的 Windows 桌面控制中心**

用 Rust 从零重写 —— 原生蓝牙协议栈、单 exe、约 3.4 MB。
实时电量 · 降噪切换 · 系统托盘常驻 · 双主题界面

[![Rust](https://img.shields.io/badge/Rust-1.80%2B-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?logo=windows&logoColor=white)](#安装)
[![License](https://img.shields.io/badge/License-MIT-green)](LICENSE)
[![Tests](https://img.shields.io/badge/tests-21%20passed-brightgreen)](#测试)
[![Release](https://img.shields.io/github/v/release/777-shj/buds-rs?label=release)](https://github.com/777-shj/buds-rs/releases)

<img src="docs/screenshot-light.png" alt="浅色主题" width="330">&nbsp;&nbsp;&nbsp;<img src="docs/screenshot-dark.png" alt="暗色主题" width="330">

*「纸与墨」双主题：浅色（纸）· 深色（墨）*

</div>

---

## 功能

| 功能 | 说明 |
|---|---|
| 🔋 **实时电量** | 左耳 / 右耳 / 充电盒 百分比，液位动画，充电时显示 ⚡ 与「充电中」 |
| 🎧 **降噪切换** | 关闭 / 降噪 / 通透 三档，点击后向设备发送指令并读回确认 |
| 🔗 **自动发现** | 自动枚举已连接的蓝牙设备，按名称识别小米耳机，无需手动填 MAC |
| 📌 **系统托盘** | 常驻托盘，右键菜单可显示窗口、切换降噪、退出 |
| 🚀 **开机自启** | 应用内开关，写入当前用户注册表 Run 项（无需管理员权限），随用随开 |
| 🎨 **双主题** | 浅色 / 深色一键切换；耳机/充电盒轮廓来自 AI 生成剪影，液位与高光由代码渲染 |
| 📦 **单文件** | 约 3.4 MB 的单个 exe，无运行库依赖 |

> 不支持 Windows 原生蓝牙以外的协议栈；只针对 **Redmi Buds 6 青春版 / Lite（N79A，VID 0x2717，PID 0x508A）** 的 RCSP 协议做过实测，其他小米耳机可能不兼容。

## 界面预览

| 浅色 · 充电中 | 暗色 · 充电中 |
|---|---|
| ![](docs/screenshot-light.png) | ![](docs/screenshot-dark.png) |

- **电量**：耳机与充电盒轮廓里灌入液体，液面随电量升降；充电时液面波动、闪电徽标亮起。
- **降噪模式**：分段控件，点击立即跟手，设备读回后显示「✓ 已确认 · 降噪」。
- **日志**：底部可折叠，记录连接与协议收发。

## 安装

### 下载 Release（推荐）

到 [Releases](https://github.com/777-shj/buds-rs/releases) 页面下载最新的 `buds-rs.exe`，双击运行即可。

> ⚠️ 请从**非沙箱/非受限目录**运行（如桌面、`%LOCALAPPDATA%`），否则系统可能拒绝创建托盘图标。

### 从源码构建

需要 [Rust](https://rustup.rs/)（1.80+）与 Windows 10/11。

```powershell
git clone https://github.com/777-shj/buds-rs.git
cd buds-rs
cargo build --release
# 产物：target\release\buds-rs.exe
```

**使用 GNU 工具链**（无需安装 Windows SDK，推荐）：

```bat
build-gnu.bat build --release
```

> 脚本会自动定位 `CARGO_HOME` / `RUSTUP_HOME` / MinGW；如路径不同，设置环境变量 `MINGW_BIN` 指向含 `gcc.exe`、`dlltool.exe`、`ld.exe` 的目录。

## 使用

1. 在 Windows 设置中把耳机与电脑配对并**连接**。
2. 运行 `buds-rs.exe`，程序会自动找到耳机并连接（约 1–3 秒）。
3. 主窗口查看电量、切换降噪模式；右上角图标切换浅色/深色主题。
4. 关闭窗口不会退出程序，可从托盘图标再次打开或退出。

### 命令行参数

| 参数 | 说明 |
|---|---|
| `--dark` | 以深色主题启动 |
| `--demo=charge` | 演示模式：注入假数据（充电中，100/100/64） |
| `--demo=low` | 演示模式：低电量（12/8/30，关闭降噪） |
| `--demo=mixed` | 演示模式：左耳充电、右耳 45%、充电盒 0% |
| `--demo=full` | 演示模式：充电盒充电中（88/91/100） |
| `--demo=off` | 演示模式：未连接状态 |

演示模式**不连接真实设备**，仅用于界面验收。

## 技术实现

### 协议（RCSP）

通过 Windows Winsock 的 **RFCOMM** 直连耳机的 `0000FD2D-0000-1000-8000-00805F9B34FB` 服务（通道 29），**免认证直连**。

- **帧格式**：`FE DC BA <flags> <op> <len:u16 BE> <counter> <payload...> EF`
- **电量**：身份响应 `op 0x02` 的 TLV `attr 0x07`（3 字节：左耳/右耳/充电盒，最高位为充电中标志，`0xFF` = 未知）
- **降噪**：`op 0x08`，payload `02 04 <mode>`（0 关闭 / 1 降噪 / 2 通透）
- **降噪读回**：CommonConfig `0x0B` 读回 `mode level`

> 常见坑：`len` 只计算 `counter + payload`，多写 1 字节会让所有 config id 错位、读空。
> 电量**不能**取 CommonConfig `0x0A` 的值（那恒为 `07 07`，不是电量）。

### 模块结构

```
src/
├── main.rs       # eframe App、动画、演示模式、后台 Worker
├── ui.rs         # 「纸与墨」双主题、字体注册、卡片/分段控件/矢量图标
├── art.rs        # 液位容器渲染：AI 剪影蒙版 + 液体/玻璃/高光/气泡
├── mask.rs       # 嵌入的 AI 生成剪影蒙版与图标 RGBA（include_bytes!）
├── autostart.rs  # 开机自启：注册表 Run 项读写
├── bt.rs         # Winsock SDP + RFCOMM（含 recv 超时以响应 UI 指令）
├── discovery.rs  # 已连接蓝牙设备枚举（动态绑定 bthprops.cpl）
├── protocol.rs   # RCSP 帧编解码、电量/降噪解析
└── tray.rs       # 独立线程托盘 + 菜单 + 消息泵
```

### 美术资源

`assets/` 中的耳机与充电盒剪影来自 AI 生成图（`buds/make_blue_art.py` 提取实心蒙版并生成蓝色透明 PNG）：
- `earbud_mask.bin` / `case_mask.bin` — 液位容器的轮廓蒙版
- `icon256.rgba` / `tray32.rgba` — 透明背景的蓝色耳机图标（窗口/托盘）
- `app.ico` — 多尺寸图标，由 `build.rs` 用 `windres` 编进 exe
- `earbud_blue.png` / `case_blue.png` — 透明背景蓝色美术图（文档/预览用）

### 测试

```powershell
cargo test --bins
```

21 个单元测试：协议帧与实机抓包比对、电量解析、降噪读回、整包 146 字节解析、美术光栅器、蒙版、蓝牙名称匹配、开机自启等。

### 已知限制

- 仅 Windows（依赖 Win32 蓝牙 API）。
- 降噪只有三档（关闭/降噪/通透），没有强度档位。
- 界面语言为简体中文。
- 电量依赖设备上报，充电盒可能不报电量（显示 `--`）。

## 参与贡献

欢迎 Issue 与 PR，见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 许可证

[MIT](LICENSE)

## 致谢

- 协议研究参考了开源项目 [MiBudsClient](https://github.com/ThePBone/MiBudsClient) 与小米小爱 SPP 文档。
- 界面由 [egui](https://github.com/emilk/egui) / [eframe](https://github.com/emilk/egui/tree/master/crates/eframe) 渲染。
- 本项目为独立实现，与小米、Redmi 官方无关。

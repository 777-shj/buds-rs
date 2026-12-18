//! 视觉系统：「纸与墨」
//!
//! - **浅色（纸）**：暖白纸面 + 墨蓝主色 + 极淡投影，像一张印着线稿的卡片。
//! - **暗色（墨）**：深墨底 + 冷青主色 + 微弱冷光，像仪表盘。
//!
//! 全部图形用代码画（`art.rs` 的 SDF 光栅 + 这里的矢量路径），
//! 不依赖图片资源，也不依赖 emoji 字体（emoji 在很多机器上是方框）。

use egui::{Color32, Painter, Pos2, Rect, RichText, Rounding, Shape, Stroke, Vec2};

use crate::art::{rgb, Rgba};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    Light,
    Dark,
}

impl Theme {
    pub fn toggled(self) -> Self {
        match self {
            Theme::Light => Theme::Dark,
            Theme::Dark => Theme::Light,
        }
    }
}

/// 一套配色。字段按用途命名，方便两套主题互换。
pub struct Palette {
    /// 窗口底
    pub bg: Color32,
    /// 卡片底
    pub surface: Color32,
    /// 卡片底（略深，用于凹陷/轨道）
    pub well: Color32,
    /// 卡片描边
    pub stroke: Stroke,
    /// 主文字
    pub text: Color32,
    /// 次要文字
    pub muted: Color32,
    /// 极淡的文字（分隔线、禁用）
    pub faint: Color32,
    /// 主强调色
    pub accent: Color32,
    /// 主强调色上的文字
    pub on_accent: Color32,
    /// 选中态底色（很淡的强调色）
    pub accent_soft: Color32,
    /// 正常
    pub ok: Color32,
    /// 偏低
    pub warn: Color32,
    /// 告急
    pub danger: Color32,
    /// 卡片投影强度
    pub shadow: u8,
    /// 是否画外发光
    pub glow: bool,
    /// 液体容器外观
    pub liquid: LiquidLook,
}

/// 液体电量图的配色（给 `art.rs` 用）。
pub struct LiquidLook {
    pub glass: Rgba,
    pub outline: Rgba,
    pub fill: Rgba,
    pub surface: Rgba,
    pub spec: Rgba,
    pub accent: Rgba,
}

fn c(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

fn ca(hex: u32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, a)
}

pub fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Light => Palette {
            bg: c(0xF6_F4_EF),
            surface: c(0xFF_FF_FF),
            well: c(0xEE_EB_E4),
            stroke: Stroke::new(1.0, ca(0x1A_1D_24, 26)),
            text: c(0x1A_1D_24),
            muted: c(0x6B_70_7A),
            faint: c(0xA8_AC_B4),
            accent: c(0x1F_4F_D8),
            on_accent: c(0xFF_FF_FF),
            accent_soft: ca(0x1F_4F_D8, 30),
            ok: c(0x2E_6B_E6),
            warn: c(0xDC_7A_08),
            danger: c(0xD6_40_3F),
            shadow: 20,
            glow: false,
            liquid: LiquidLook {
                glass: rgb(0x1A_1D_24, 0.045),
                outline: rgb(0x1A_1D_24, 0.50),
                fill: rgb(0x2E_6B_E6, 1.0),
                surface: rgb(0xFF_FF_FF, 1.0),
                spec: rgb(0xFF_FF_FF, 1.0),
                accent: rgb(0x1F_4F_D8, 1.0),
            },
        },
        Theme::Dark => Palette {
            bg: c(0x0C_0E_12),
            surface: c(0x15_18_1F),
            well: c(0x0F_12_17),
            stroke: Stroke::new(1.0, ca(0xFF_FF_FF, 22)),
            text: c(0xE8_EA_EE),
            muted: c(0x8B_91_9C),
            faint: c(0x4C_52_5C),
            accent: c(0x4F_9D_FF),
            on_accent: c(0x08_0A_0E),
            accent_soft: ca(0x4F_9D_FF, 38),
            ok: c(0x5B_9E_FF),
            warn: c(0xF5_B3_38),
            danger: c(0xF7_76_6E),
            shadow: 0,
            glow: true,
            liquid: LiquidLook {
                glass: rgb(0xFF_FF_FF, 0.05),
                outline: rgb(0xFF_FF_FF, 0.38),
                fill: rgb(0x5B_9E_FF, 1.0),
                surface: rgb(0xFF_FF_FF, 1.0),
                spec: rgb(0xFF_FF_FF, 1.0),
                accent: rgb(0x4F_9D_FF, 1.0),
            },
        },
    }
}

impl Palette {
    /// 按电量百分比选颜色。
    pub fn battery_color(&self, pct: Option<u8>) -> Color32 {
        match pct {
            None => self.faint,
            Some(p) if p <= 15 => self.danger,
            Some(p) if p <= 35 => self.warn,
            Some(_) => self.ok,
        }
    }

    /// 电量对应的液体填充色（Rgba，给 `art.rs`）。
    pub fn liquid_fill(&self, pct: Option<u8>) -> Rgba {
        let col = self.battery_color(pct);
        [
            col.r() as f32 / 255.0,
            col.g() as f32 / 255.0,
            col.b() as f32 / 255.0,
            1.0,
        ]
    }
}

/// 字体族名（注册在 `fonts()` 里）。
pub const FONT_UI: &str = "ui";
pub const FONT_NUM: &str = "num";

/// 注册字体：Segoe UI（西文）+ 微软雅黑（中文）+ Bahnschrift（数字）。
///
/// egui 自带字体不含中文，必须手动加载，否则中文全是方框。
///
/// ⚠️ **必须在第一帧之前调用**（eframe 的 creation callback 里）：
/// `ctx.set_fonts()` 只是把定义存进 memory，真正装载发生在下一次 `begin_pass`。
/// 如果在 `update()` 里调用、同一帧又用 `FontFamily::Name(..)` 画字，
/// 会 panic：`FontFamily::Name("ui") is not bound to any fonts`。
///
/// 读不到系统字体时回退到 egui 内置字体族名，保证 `Name("ui")` / `Name("num")`
/// 始终有绑定（此时中文会是方框，但程序不会崩）。
pub fn install_fonts(ctx: &egui::Context) {
    let key = egui::Id::new("buds_fonts_v3");
    if ctx.data(|d| d.get_temp::<bool>(key)) == Some(true) {
        return;
    }

    let mut fonts = egui::FontDefinitions::default();
    // 先记下内置族名，作为兜底
    let builtin: Vec<String> = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    let mut load = |name: &str, path: &str| -> bool {
        match std::fs::read(path) {
            Ok(bytes) => {
                fonts
                    .font_data
                    .insert(name.to_owned(), egui::FontData::from_owned(bytes));
                true
            }
            Err(e) => {
                eprintln!("[font] 读取失败 {path}: {e}");
                false
            }
        }
    };

    // 西文正文
    let ui_ok = load("segoe", r"C:\Windows\Fonts\segoeui.ttf");
    load("segoe-semibold", r"C:\Windows\Fonts\seguisb.ttf");
    // 数字/仪表（等宽数字，观感更像仪表）
    let num_ok = load("bahnschrift", r"C:\Windows\Fonts\bahnschrift.ttf");
    // 中文（必须放进去，否则中文是方框）
    let cjk_ok = load("msyh", r"C:\Windows\Fonts\msyh.ttc")
        || load("msyh", r"C:\Windows\Fonts\msyh.ttf")
        || load("msyh", r"C:\Windows\Fonts\simhei.ttf")
        || load("msyh", r"C:\Windows\Fonts\Deng.ttf");

    let mut ui_chain = Vec::new();
    if ui_ok {
        ui_chain.push("segoe".to_owned());
        ui_chain.push("segoe-semibold".to_owned());
    }
    if cjk_ok {
        ui_chain.push("msyh".to_owned());
    }
    // 兜底：内置字体放最后，族永远非空
    ui_chain.extend(builtin.iter().cloned());
    if ui_chain.is_empty() {
        // 连内置都没有（default_fonts 关掉了）：硬塞一个名字避免 panic
        ui_chain.push("Hack".to_owned());
    }

    let mut num_chain = Vec::new();
    if num_ok {
        num_chain.push("bahnschrift".to_owned());
    }
    num_chain.extend(ui_chain.iter().cloned());

    fonts
        .families
        .insert(egui::FontFamily::Proportional, ui_chain.clone());
    fonts
        .families
        .insert(egui::FontFamily::Monospace, ui_chain.clone());
    fonts
        .families
        .insert(egui::FontFamily::Name(FONT_UI.into()), ui_chain);
    fonts
        .families
        .insert(egui::FontFamily::Name(FONT_NUM.into()), num_chain);

    ctx.set_fonts(fonts);
    ctx.data_mut(|d| d.insert_temp(key, true));
}

/// 给 egui 全局套上主题样式。
pub fn apply_style(ctx: &egui::Context, theme: Theme) {
    let p = palette(theme);
    let mut style = (*ctx.style()).clone();

    style.visuals.panel_fill = p.bg;
    style.visuals.window_fill = p.bg;
    style.visuals.extreme_bg_color = p.well;
    style.visuals.override_text_color = Some(p.text);
    style.visuals.hyperlink_color = p.accent;

    let w = &mut style.visuals.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.bg_stroke = p.stroke;
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.muted);
    w.inactive.bg_fill = p.well;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.weak_bg_fill = p.well;
    w.hovered.bg_fill = p.accent_soft;
    w.hovered.bg_stroke = Stroke::new(1.0, p.accent.gamma_multiply(0.5));
    w.active.bg_fill = p.accent;
    w.active.bg_stroke = Stroke::NONE;
    w.open.bg_fill = p.well;
    w.open.bg_stroke = Stroke::NONE;

    style.visuals.selection.bg_fill = p.accent.gamma_multiply(0.32);
    style.visuals.selection.stroke = Stroke::new(1.5, p.accent);
    style.visuals.window_stroke = Stroke::new(1.0, p.stroke.color);
    style.visuals.window_shadow = egui::epaint::Shadow {
        offset: Vec2::new(0.0, 8.0),
        blur: 24.0,
        spread: 0.0,
        color: ca(0x00_00_00, p.shadow),
    };

    // 圆角与间距
    let r = Rounding::same(14.0);
    w.noninteractive.rounding = r;
    w.inactive.rounding = r;
    w.hovered.rounding = r;
    w.active.rounding = r;
    w.open.rounding = r;
    style.spacing.item_spacing = Vec2::new(10.0, 10.0);
    style.spacing.button_padding = Vec2::new(14.0, 9.0);
    style.spacing.window_margin = egui::Margin::same(20.0);
    style.spacing.menu_margin = egui::Margin::same(8.0);
    style.spacing.indent = 16.0;

    // 默认正文字号
    for (_k, v) in style.text_styles.iter_mut() {
        if matches!(_k, egui::TextStyle::Body) {
            *v = egui::FontId::new(13.0, egui::FontFamily::Name(FONT_UI.into()));
        }
    }

    ctx.set_style(style);
}

// ── 文字辅助 ────────────────────────────────────────────────────────────

fn ui_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(FONT_UI.into()))
}

fn num_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(FONT_NUM.into()))
}

/// 正文字体（Segoe UI + 微软雅黑）。
pub fn font_ui(size: f32) -> egui::FontId {
    ui_font(size)
}

/// 数字字体（Bahnschrift，等宽数字，像仪表）。
pub fn font_num(size: f32) -> egui::FontId {
    num_font(size)
}

/// 标题级文字。
pub fn title(text: impl Into<String>, size: f32, p: &Palette) -> RichText {
    RichText::new(text).font(ui_font(size)).color(p.text)
}

/// 次要文字。
pub fn label(text: impl Into<String>, size: f32, p: &Palette) -> RichText {
    RichText::new(text).font(ui_font(size)).color(p.muted)
}

/// 数字（仪表字体）。
pub fn num(text: impl Into<String>, size: f32, col: Color32) -> RichText {
    RichText::new(text).font(num_font(size)).color(col)
}

// ── 卡片 ────────────────────────────────────────────────────────────────

/// 画一张纸感卡片：柔和投影 + 圆角底 + 极细描边。
///
/// 投影用多层偏移圆角矩形模拟（`Shadow::as_shape` 会画羽化矩形，
/// 但它带 alpha 混合开销且与卡片圆角不齐，这里手工叠层更可控）。
pub fn card(painter: &Painter, rect: Rect, p: &Palette, radius: f32) {
    if p.shadow > 0 {
        for i in 1..=5 {
            let grow = i as f32 * 1.6;
            let alpha = p.shadow / (i as u8 * 2 + 2);
            painter.rect_filled(
                rect.expand(grow * 0.4).translate(Vec2::new(0.0, grow * 0.9)),
                radius + grow,
                ca(0x1A_1D_24, alpha),
            );
        }
    }
    if p.glow {
        // 暗色主题：向外三圈很淡的冷光
        for i in 1..=3 {
            let grow = i as f32 * 2.0;
            painter.rect_stroke(
                rect.expand(grow),
                radius + grow,
                Stroke::new(1.0, ca(0x4F_9D_FF, (10 / i) as u8)),
            );
        }
    }
    painter.rect(rect, radius, p.surface, p.stroke);
}

/// 画一张凹陷的「井」（分段控件轨道、输入框背景）。
pub fn well(painter: &Painter, rect: Rect, p: &Palette, radius: f32) {
    painter.rect(rect, radius, p.well, Stroke::NONE);
}

// ── 分段控件 ────────────────────────────────────────────────────────────

/// 一组互斥选项，带滑动滑块动画。
///
/// `pos` 是当前滑块位置（0..n-1 的浮点），由调用方保存并逐帧向目标插值。
/// 返回用户是否点了某个选项，以及点了第几个。
pub fn segmented(
    ui: &mut egui::Ui,
    items: &[&str],
    pos: f32,
    p: &Palette,
    enabled: bool,
) -> Option<usize> {
    let h = 38.0;
    let pad = 3.0;
    let avail = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, h), egui::Sense::hover());
    let radius = h * 0.5;
    well(ui.painter(), rect, p, radius);

    let n = items.len().max(1) as f32;
    let seg_w = (rect.width() - pad * 2.0) / n;
    let mut clicked = None;

    // 滑块（先画，文字压在上面）
    let knob_x = rect.left() + pad + seg_w * pos.clamp(0.0, n - 1.0);
    let knob = Rect::from_min_size(
        Pos2::new(knob_x, rect.top() + pad),
        Vec2::new(seg_w, rect.height() - pad * 2.0),
    );
    if p.glow {
        for i in 1..=3 {
            let g = i as f32 * 2.0;
            ui.painter().rect_stroke(
                knob.expand(g),
                radius - pad + g,
                Stroke::new(1.0, ca(0x4F_9D_FF, (26 / i) as u8)),
            );
        }
    } else {
        // 滑块投影
        ui.painter().rect_filled(
            knob.translate(Vec2::new(0.0, 1.5)),
            radius - pad,
            ca(0x1A_1D_24, 28),
        );
    }
    ui.painter().rect(knob, radius - pad, p.surface, Stroke::NONE);

    for (i, text) in items.iter().enumerate() {
        let seg = Rect::from_min_size(
            Pos2::new(rect.left() + pad + seg_w * i as f32, rect.top() + pad),
            Vec2::new(seg_w, rect.height() - pad * 2.0),
        );
        // 文字颜色按「离滑块多近」插值，滑块滑过时平滑变色
        let near = (1.0 - (pos - i as f32).abs()).clamp(0.0, 1.0);
        let col = lerp_color(p.muted, p.text, near);
        let font = ui_font(13.0);
        let galley = ui.painter().layout_no_wrap(
            (*text).to_owned(),
            font,
            if enabled { col } else { p.faint },
        );
        let center = seg.center();
        ui.painter().galley(
            Pos2::new(center.x - galley.size().x * 0.5, center.y - galley.size().y * 0.5),
            galley,
            if enabled { col } else { p.faint },
        );

        if enabled {
            let resp = ui.interact(seg, egui::Id::new(("seg", i)), egui::Sense::click());
            if resp.hovered() {
                ui.painter().rect_stroke(
                    seg,
                    radius - pad,
                    Stroke::new(1.0, p.accent.gamma_multiply(0.45)),
                );
            }
            if resp.clicked() {
                clicked = Some(i);
            }
        }
    }
    clicked
}

// ── 图标按钮 ────────────────────────────────────────────────────────────

/// 圆形图标按钮。`icon` 决定画什么图形。
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, p: &Palette, size: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click());
    let painter = ui.painter();
    let center = rect.center();
    let r = size * 0.5;

    let hovered = resp.hovered();
    let bg = if hovered { p.accent_soft } else { p.well };
    painter.circle_filled(center, r, bg);
    if hovered {
        painter.circle_stroke(center, r, Stroke::new(1.0, p.accent.gamma_multiply(0.6)));
    }
    let col = if hovered { p.accent } else { p.muted };
    draw_icon(painter, icon, center, size * 0.46, col, Stroke::new(1.6, col));
    resp
}

/// 内联小图标（不带按钮底），用于状态行。
pub fn inline_icon(painter: &Painter, icon: Icon, center: Pos2, size: f32, col: Color32) {
    draw_icon(painter, icon, center, size, col, Stroke::new(1.5, col));
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    /// 闪电（充电中）
    Bolt,
    /// 环形箭头（刷新）
    Refresh,
    /// 月亮（切到暗色）
    Moon,
    /// 太阳（切到浅色）
    Sun,
    /// 连接状态点
    Dot,
    /// 对勾
    Check,
    /// 耳机
    Earbud,
    /// 展开箭头
    ChevronDown,
    /// 收起箭头
    ChevronUp,
}

/// 用矢量路径画图标。`s` 为图标半径。
pub fn draw_icon(painter: &Painter, icon: Icon, c: Pos2, s: f32, col: Color32, stroke: Stroke) {
    match icon {
        Icon::Dot => {
            painter.circle_filled(c, s * 0.42, col);
        }

        Icon::Bolt => {
            // 闪电 = 两个交叠的三角形（epaint 只支持凸多边形填充，不能画六边形闪电）
            let tri = |pts: [(f32, f32); 3]| -> Shape {
                Shape::convex_polygon(
                    pts.iter()
                        .map(|(x, y)| Pos2::new(c.x + x * s, c.y + y * s))
                        .collect(),
                    col,
                    Stroke::NONE,
                )
            };
            // 上半：尖端朝上
            painter.add(tri([(0.26, -0.96), (-0.56, 0.12), (0.10, -0.10)]));
            // 下半：尖端朝下
            painter.add(tri([(-0.26, 0.96), (0.56, -0.12), (-0.10, 0.10)]));
        }

        Icon::Refresh => {
            // 开口圆弧 + 箭头
            let r = s * 0.72;
            let a0 = -2.2_f32;
            let a1 = 2.2_f32;
            let steps = 28;
            let pts: Vec<Pos2> = (0..=steps)
                .map(|i| {
                    let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
                    Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r)
                })
                .collect();
            painter.add(Shape::line(pts.clone(), stroke));
            // 箭头：弧线末端的小三角
            let end = pts[pts.len() - 1];
            let prev = pts[pts.len() - 2];
            let dir = (end - prev).normalized();
            let n = Vec2::new(-dir.y, dir.x);
            let tip = end + dir * s * 0.34;
            let a = end - dir * s * 0.10 + n * s * 0.26;
            let b = end - dir * s * 0.10 - n * s * 0.26;
            painter.add(Shape::convex_polygon(vec![tip, a, b], col, Stroke::NONE));
        }

        Icon::Moon => {
            // 月牙 = 外圆减去一个向右偏移的内圆。
            // epaint 的填充是「从顶点 0 扇形三角化」，只支持凸多边形，
            // 所以用 Mesh 手工三角化：外弧与内弧之间的四边形条带。
            let r = s * 0.80;
            // 圆心右移，让月牙（偏左）的视觉重心落在图标中心
            let oc = Pos2::new(c.x + s * 0.21, c.y);
            let ic = Pos2::new(oc.x + r * 0.42, oc.y - r * 0.10);
            let r2 = r * 0.98;
            // 两圆交点
            let d = oc.distance(ic);
            let a = (r * r - r2 * r2 + d * d) / (2.0 * d);
            let h = (r * r - a * a).max(0.0).sqrt();
            let dir = Vec2::new((ic.x - oc.x) / d, (ic.y - oc.y) / d);
            let perp = Vec2::new(-dir.y, dir.x);
            let mid = oc + dir * a;
            let p1 = mid + perp * h;
            let p2 = mid - perp * h;
            // 两段弧都走「背离内圆心」的一侧
            let through = (-dir.y).atan2(-dir.x);
            let rel = |cc: Pos2, p: Pos2| -> f32 {
                let mut ang = (p.y - cc.y).atan2(p.x - cc.x) - through;
                while ang > std::f32::consts::PI {
                    ang -= std::f32::consts::TAU;
                }
                while ang <= -std::f32::consts::PI {
                    ang += std::f32::consts::TAU;
                }
                ang
            };
            let (o1, o2) = (rel(oc, p1), rel(oc, p2));
            let (i1, i2) = (rel(ic, p1), rel(ic, p2));

            let steps = 28usize;
            let mut mesh = egui::epaint::Mesh::default();
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let ao = through + o1 + (o2 - o1) * t;
                let ai = through + i1 + (i2 - i1) * t;
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: Pos2::new(oc.x + ao.cos() * r, oc.y + ao.sin() * r),
                    uv: egui::epaint::WHITE_UV,
                    color: col,
                });
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: Pos2::new(ic.x + ai.cos() * r2, ic.y + ai.sin() * r2),
                    uv: egui::epaint::WHITE_UV,
                    color: col,
                });
            }
            for i in 0..steps as u32 {
                let v0 = i * 2;
                mesh.indices
                    .extend_from_slice(&[v0, v0 + 1, v0 + 2, v0 + 2, v0 + 1, v0 + 3]);
            }
            painter.add(Shape::mesh(mesh));
        }

        Icon::Sun => {
            let r = s * 0.36;
            painter.circle_filled(c, r, col);
            for i in 0..8 {
                let a = std::f32::consts::TAU * (i as f32 / 8.0);
                let d = Vec2::new(a.cos(), a.sin());
                painter.line_segment(
                    [c + d * s * 0.62, c + d * s * 0.92],
                    stroke,
                );
            }
        }

        Icon::Check => {
            painter.add(Shape::line(
                vec![
                    Pos2::new(c.x - s * 0.48, c.y + s * 0.02),
                    Pos2::new(c.x - s * 0.12, c.y + s * 0.38),
                    Pos2::new(c.x + s * 0.52, c.y - s * 0.36),
                ],
                stroke,
            ));
        }

        Icon::Earbud => {
            // 极简耳机：圆头 + 柄
            let head = Pos2::new(c.x - s * 0.10, c.y - s * 0.28);
            painter.circle_filled(head, s * 0.44, col);
            painter.line_segment(
                [Pos2::new(c.x + s * 0.16, c.y - s * 0.14), Pos2::new(c.x + s * 0.16, c.y + s * 0.72)],
                Stroke::new(stroke.width * 1.8, col),
            );
        }

        Icon::ChevronDown => {
            painter.add(Shape::line(
                vec![
                    Pos2::new(c.x - s * 0.42, c.y - s * 0.18),
                    Pos2::new(c.x, c.y + s * 0.22),
                    Pos2::new(c.x + s * 0.42, c.y - s * 0.18),
                ],
                stroke,
            ));
        }

        Icon::ChevronUp => {
            painter.add(Shape::line(
                vec![
                    Pos2::new(c.x - s * 0.42, c.y + s * 0.18),
                    Pos2::new(c.x, c.y - s * 0.22),
                    Pos2::new(c.x + s * 0.42, c.y + s * 0.18),
                ],
                stroke,
            ));
        }
    }
}

// ── 小部件 ──────────────────────────────────────────────────────────────

/// 状态徽标：小圆点 + 文字。
pub fn status_pill(ui: &mut egui::Ui, text: &str, col: Color32, p: &Palette) {
    ui.horizontal(|ui| {
        let dot_r = 3.5;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(dot_r * 2.0 + 2.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), dot_r, col);
        ui.label(label(text, 11.5, p));
    });
}

/// 一条细分隔线。
pub fn hairline(ui: &mut egui::Ui, p: &Palette) {
    let avail = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, 1.0), egui::Sense::hover());
    ui.painter().line_segment(
        [rect.left_top(), rect.right_top()],
        Stroke::new(1.0, p.stroke.color.gamma_multiply(0.7)),
    );
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
        (a.a() as f32 + (b.a() as f32 - a.a() as f32) * t) as u8,
    )
}

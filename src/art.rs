//! 程序化美术：有符号距离场（SDF）光栅器 + 耳机/充电盒/图标。
//!
//! 所有图形都用代码画，不依赖图片资源或 emoji 字体：
//! - **耳机**：带柄入耳式的侧影 —— 圆头、斜出的导音管、硅胶耳塞、细长柄；
//!   电量是灌在「玻璃壳」里的液体：壳有壁厚，液面带正弦波。
//! - **充电盒**：鹅卵石形，带盖缝、凹槽与条形指示灯。
//! - **应用/托盘图标**：圆角方块 + 一对耳机字形。
//!
//! 光栅直接写 8 位 RGBA，不做浮点累积；抗锯齿用 `coverage = clamp(0.5 - d_px, 0, 1)`（d 为像素单位距离）。
//! 明暗不靠贴图：取距离场的法线，光从左上来，朝光的壁面提亮、背光的壁面压暗。

/// 直线 alpha 的 RGBA（0..1）。
pub type Rgba = [f32; 4];

/// 一张光栅画布（直通 8 位 RGBA）。
pub struct Canvas {
    pub w: u32,
    pub h: u32,
    px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            w,
            h,
            px: vec![0; (w * h * 4) as usize],
        }
    }

    /// 逐像素着色。`shade(ux, uy)` 返回该点的直线 alpha 颜色（覆盖率已乘进 alpha）。
    fn shade<F: Fn(f32, f32) -> Rgba>(&mut self, unit_w: f32, unit_h: f32, shade: F) {
        let sx = unit_w / self.w as f32;
        let sy = unit_h / self.h as f32;
        for y in 0..self.h {
            let uy = (y as f32 + 0.5) * sy;
            for x in 0..self.w {
                let c = shade((x as f32 + 0.5) * sx, uy);
                if c[3] <= 0.0 {
                    continue;
                }
                let o = ((y * self.w + x) * 4) as usize;
                for k in 0..4 {
                    self.px[o + k] = (c[k].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
            }
        }
    }

    /// 输出非预乘 RGBA 字节。
    pub fn into_bytes(self) -> Vec<u8> {
        self.px
    }
}

// ── SDF 基元（单位坐标）────────────────────────────────────────────────

fn sd_circle(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    (px - cx).hypot(py - cy) - r
}

fn sd_capsule(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay)).clamp(0.0, 1.0);
    (pax - bax * h).hypot(pay - bay * h) - r
}

fn sd_rrect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hw + r;
    let qy = (py - cy).abs() - hh + r;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// 竖直的圆台：上端圆心 `(cx, y_top)` 半径 `r_top`，下端圆心 `(cx, y_bot)` 半径 `r_bot`。
fn sd_round_cone(px: f32, py: f32, cx: f32, y_top: f32, y_bot: f32, r_top: f32, r_bot: f32) -> f32 {
    let h = y_bot - y_top;
    let b = (r_top - r_bot) / h;
    let a = (1.0 - b * b).sqrt();
    let qx = (px - cx).abs();
    let qy = py - y_top;
    let k = qy * a - qx * b;
    if k < 0.0 {
        return qx.hypot(qy) - r_top;
    }
    if k > a * h {
        return qx.hypot(qy - h) - r_bot;
    }
    qx * a + qy * b - r_top
}

/// 平滑并集（让头、导音管、耳塞、柄融合成一体，而不是几个圆硬拼）。
fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

// ── 耳机剪影 ────────────────────────────────────────────────────────────

/// 左耳各部件（单位坐标）：圆心 + 半径。
const HEAD: (f32, f32, f32) = (63.0, 39.0, 23.0); // 头
const TIP: (f32, f32, f32) = (23.0, 58.0, 12.0); // 硅胶耳塞
const NOZZLE: (f32, f32, f32, f32, f32) = (48.0, 46.0, 30.0, 55.0, 6.5); // 导音管：两端 + 半径
const STEM_X: f32 = 72.0;
const STEM_TOP: (f32, f32) = (52.0, 9.0); // 柄：上端 y + 半径
const STEM_BOT: (f32, f32) = (115.4, 7.6); // 柄：下端 y + 半径

/// 耳机在单位盒 100×140 内的距离场。
///
/// `mirror=true` 时左右镜像（右耳朝右），这样两只耳塞并排时是「面对面」的。
fn sd_earbud(ux: f32, uy: f32, mirror: bool) -> f32 {
    let x = if mirror { 100.0 - ux } else { ux };
    let head = sd_circle(x, uy, HEAD.0, HEAD.1, HEAD.2);
    let nozzle = sd_capsule(x, uy, NOZZLE.0, NOZZLE.1, NOZZLE.2, NOZZLE.3, NOZZLE.4);
    let tip = sd_circle(x, uy, TIP.0, TIP.1, TIP.2);
    let stem = sd_round_cone(x, uy, STEM_X, STEM_TOP.0, STEM_BOT.0, STEM_TOP.1, STEM_BOT.1);
    smin(smin(smin(head, nozzle, 4.0), tip, 2.5), stem, 10.0)
}

/// 耳机的单位包围盒（液体灌装的上下界）。
const BUD_Y0: f32 = 16.0;
const BUD_Y1: f32 = 123.0;

/// 充电盒在单位盒 120×96 内的距离场（鹅卵石：上盖圆角小、盒底圆角大）。
fn sd_case(ux: f32, uy: f32) -> f32 {
    let r = if uy > 47.0 { 26.0 } else { 30.0 };
    sd_rrect(ux, uy, 60.0, 49.0, 55.0, 39.0, r)
}

const CASE_Y0: f32 = 10.0;
const CASE_Y1: f32 = 88.0;

/// 液体外观。
pub struct LiquidStyle {
    /// 空腔（未灌装部分）的玻璃色
    pub glass: Rgba,
    /// 轮廓线
    pub outline: Rgba,
    /// 液体主色
    pub liquid: Rgba,
    /// 液面高光 / 气泡
    pub surface: Rgba,
    /// 容器高光（左上）
    pub spec: Rgba,
    /// 充电指示灯 / 触控区
    pub accent: Rgba,
}

/// 画一只耳机（或充电盒）的「液体电量」图。
///
/// * `frac` 0..1 电量比例
/// * `phase` 液面波相位（弧度）
/// * `charging` 是否充电中（亮起指示灯 / 液面更亮 / 冒泡）
pub fn render_vessel(
    kind: Vessel,
    h_px: u32,
    frac: f32,
    phase: f32,
    charging: bool,
    st: &LiquidStyle,
) -> (Vec<u8>, u32, u32) {
    let (unit_w, unit_h) = kind.unit_size();
    let w_px = ((h_px as f32) * unit_w / unit_h).round().max(1.0) as u32;
    let mut canvas = Canvas::new(w_px, h_px);
    let px = unit_h / h_px as f32; // 像素 → 单位
    let (y0, y1) = kind.y_range();
    let f = frac.clamp(0.0, 1.0);
    let level_y = y0 + (1.0 - f) * (y1 - y0);
    // 满电 / 空电时液面归于平静
    let calm = 1.0 - (2.0 * f - 1.0).abs().powi(8);
    let amp = if charging { 2.0 } else { 0.8 } * calm;
    let liquid = if charging { brighten(st.liquid, 0.06) } else { st.liquid };
    let mirror = kind == Vessel::RightBud;
    let wall = kind.wall() / px; // 玻璃壁厚（像素）
    let e = px * 0.75; // 求法线的差分步长

    canvas.shade(unit_w, unit_h, |ux, uy| {
        let d0 = kind.sdf(ux, uy);
        let d = d0 / px; // 像素距离，>0 在形状外
        let cov = (0.5 - d).clamp(0.0, 1.0);
        if cov <= 0.0 {
            return [0.0; 4];
        }
        let x = if mirror { 100.0 - ux } else { ux };
        // 外法线；光从左上来，朝光的壁面 ndl > 0，背光的 ndl < 0
        let gx = kind.sdf(ux + e, uy) - d0;
        let gy = kind.sdf(ux, uy + e) - d0;
        let ndl = -(gx * 0.6 + gy * 0.8) / gx.hypot(gy).max(1e-6);
        let lit = ndl.max(0.0);
        let dim = (-ndl).max(0.0);

        // 玻璃壳：壁厚以内是实心的壳，只有内腔装液体
        let inner = -d - wall; // >0 在内腔
        let cav = (0.5 + inner).clamp(0.0, 1.0);
        let mut col = st.glass;
        col = over(col, st.outline, st.outline[3] * 0.16 * (1.0 - cav));

        // 液体：两道正弦波叠出的液面，上浅下深
        let wave = (ux * 0.11 + phase).sin() * amp + (ux * 0.047 - phase * 0.6).sin() * amp * 0.5;
        let depth = (uy - (level_y + wave)) / px; // >0 在液下
        let in_liq = cav * (0.5 + depth).clamp(0.0, 1.0);
        let t = ((uy - level_y) / (y1 - y0).max(1.0)).clamp(0.0, 1.0);
        col = mix(col, liquid_body(liquid, t), in_liq);

        // 体积感：液体贴壁处朝光提亮、背光压暗
        let edge = (1.0 - inner / 3.5).clamp(0.0, 1.0) * in_liq;
        col = tint(col, 0.20 * edge * lit);
        col = tint(col, -0.24 * edge * dim);

        // 充电时上浮的气泡
        if charging && in_liq > 0.5 {
            let span = (y1 - level_y - 6.0).max(0.0);
            for (bx, br, off) in kind.bubbles() {
                let prog = (phase / std::f32::consts::TAU + off).fract();
                let bd = sd_circle(x, uy, bx, y1 - 3.0 - prog * span, br) / px;
                let bc = (0.5 - bd).clamp(0.0, 1.0);
                if bc > 0.0 {
                    let ring = (1.0 - ((bd.abs() - 0.5).abs() / 0.8)).clamp(0.0, 1.0);
                    col = over(col, st.surface, st.surface[3] * bc * (0.14 + 0.34 * ring) * (1.0 - 0.6 * prog));
                }
            }
        }

        // 液面：一条亮线 + 线下的一小片柔光
        let line = (1.0 - ((depth + 0.9).abs() / 1.1)).clamp(0.0, 1.0) * cav;
        col = over(col, st.surface, st.surface[3] * line * 0.85);
        let glow = if depth > 0.0 { (1.0 - depth / 7.0).clamp(0.0, 1.0) } else { 0.0 };
        col = over(col, st.surface, st.surface[3] * glow * cav * 0.14);

        // 玻璃高光：贴轮廓的亮边、朝阳一侧的柔光、一道随形的高光
        let rim = (1.0 - ((-d - 1.4).abs() / 1.0)).clamp(0.0, 1.0);
        col = over(col, st.spec, st.spec[3] * rim * lit * 0.55);
        col = over(col, st.outline, st.outline[3] * rim * dim * 0.14);
        let sheen = (1.0 + d / 7.0).clamp(0.0, 1.0) * lit;
        col = over(col, st.spec, st.spec[3] * sheen * (0.26 - 0.16 * in_liq));
        let streak = (1.0 - ((-d - 5.5).abs() / 1.3)).clamp(0.0, 1.0) * lit * lit;
        col = over(col, st.spec, st.spec[3] * streak * (0.34 - 0.16 * in_liq));

        // 轮廓线
        let ol = (1.0 - ((d.abs() - 0.5).abs() / 0.75)).clamp(0.0, 1.0);
        col = over(col, st.outline, st.outline[3] * ol);

        // 细节：接缝 / 盖缝、凹槽、指示灯
        let (ink, led, light) = kind.details(x, uy, px, st, charging);
        col = over(col, st.outline, ink);
        col = over(col, led.0, led.1);
        col = over(col, st.surface, light);

        [col[0], col[1], col[2], col[3] * cov]
    });

    (canvas.into_bytes(), w_px, h_px)
}

/// 要画的容器种类。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vessel {
    LeftBud,
    RightBud,
    Case,
}

// ── 基于 AI 蒙版的液位容器 ─────────────────────────────────────────────

/// 蒙版容器的尺寸信息：(蒙版宽, 蒙版高, 是否镜像)。
fn vessel_mask(kind: Vessel) -> (&'static [u8], u32, u32, bool) {
    use crate::mask;
    match kind {
        Vessel::LeftBud => (mask::EARBUD, mask::EARBUD_W, mask::EARBUD_H, false),
        Vessel::RightBud => (mask::EARBUD, mask::EARBUD_W, mask::EARBUD_H, true),
        Vessel::Case => (mask::CASE, mask::CASE_W, mask::CASE_H, false),
    }
}

/// 蒙版容器的宽高比（宽/高）。
pub fn vessel_aspect(kind: Vessel) -> f32 {
    let (_, w, h, _) = vessel_mask(kind);
    w as f32 / h as f32
}

/// 用 AI 蒙版轮廓渲染「液体电量」容器。
///
/// 轮廓来自 `mask.rs`（AI 生成的黑白剪影提取），内部液体/玻璃/高光沿用 SDF 版本的质感。
/// 返回 (RGBA 非预乘, 宽, 高)。
pub fn render_vessel_masked(
    kind: Vessel,
    h_px: u32,
    frac: f32,
    phase: f32,
    charging: bool,
    st: &LiquidStyle,
) -> (Vec<u8>, u32, u32) {
    let (mask, mw, mh, mirror) = vessel_mask(kind);
    let w_px = ((h_px as f32) * mw as f32 / mh as f32).round().max(1.0) as u32;
    let mut canvas = Canvas::new(w_px, h_px);
    let f = frac.clamp(0.0, 1.0);
    let calm = 1.0 - (2.0 * f - 1.0).abs().powi(8);
    let amp = if charging { 2.2 } else { 0.9 } * calm;
    let liquid = if charging { brighten(st.liquid, 0.06) } else { st.liquid };
    // 液面在 0..1 的纵向范围内，从顶（f=1）到底（f=0）
    let level = 1.0 - f;
    // 归一化像素大小：1 像素对应的纵向比例
    let py = 1.0 / h_px as f32;

    canvas.shade(w_px as f32, h_px as f32, |px, pyy| {
        let uy = (pyy / h_px as f32).clamp(0.0, 1.0);
        let mut ux = (px / w_px as f32).clamp(0.0, 1.0);
        if mirror {
            ux = 1.0 - ux;
        }
        // 蒙版覆盖率（0..1）
        let cov = crate::mask::sample(mask, mw, mh, ux, uy);
        if cov <= 0.001 {
            return [0.0; 4];
        }

        // 液面波形：用归一化 x 坐标做正弦叠加
        let wave = (ux * 9.0 + phase).sin() * amp + (ux * 4.0 - phase * 0.6).sin() * amp * 0.5;
        let wave_n = wave / 100.0; // 单位化到 0..1 纵向比例（约 ±2%）
        let depth = (uy - (level + wave_n)) / py; // >0 在液下（像素）
        let in_liq = (0.5 + depth).clamp(0.0, 1.0);

        // 玻璃底色
        let mut col = st.glass;
        // 液体：液面处浅、底部深
        let t = ((uy - level) / (1.0 - level).max(0.05)).clamp(0.0, 1.0);
        let body = liquid_body(liquid, t);
        col = mix(col, body, in_liq);

        // 边缘体积感：靠近蒙版边缘（cov 从 1 衰减）的地方提亮/压暗
        let edge = (1.0 - cov).clamp(0.0, 1.0) * in_liq;
        let lit = (1.0 - ux) * (1.0 - uy);
        let dim = ux * uy;
        col = tint(col, 0.16 * edge * lit);
        col = tint(col, -0.20 * edge * dim);

        // 充电气泡
        if charging && in_liq > 0.5 {
            let span = (1.0 - level - 0.05).max(0.0);
            for (bx, br, off) in kind.bubbles_norm() {
                let prog = (phase / std::f32::consts::TAU + off).fract();
                let bd = ((ux - bx).hypot((uy - (1.0 - 0.04 - prog * span)) * (mh as f32 / mw as f32)) - br) / py * (1.0 / mw as f32);
                let bc = (0.5 - bd * 10.0).clamp(0.0, 1.0);
                if bc > 0.0 {
                    col = over(col, st.surface, st.surface[3] * bc * 0.35 * (1.0 - 0.6 * prog));
                }
            }
        }

        // 液面亮线 + 线下柔光
        let line = (1.0 - ((depth + 0.9).abs() / 1.1)).clamp(0.0, 1.0);
        col = over(col, st.surface, st.surface[3] * line * 0.8);
        let glow = if depth > 0.0 { (1.0 - depth / 7.0).clamp(0.0, 1.0) } else { 0.0 };
        col = over(col, st.surface, st.surface[3] * glow * 0.14);

        // 玻璃高光：靠左上的柔和亮边
        let rim = (1.0 - cov).clamp(0.0, 1.0).powi(2);
        col = over(col, st.spec, st.spec[3] * rim * lit * 0.5);

        [col[0], col[1], col[2], col[3] * cov]
    });

    (canvas.into_bytes(), w_px, h_px)
}

impl Vessel {
    /// 归一化坐标里的气泡（x 0..1、半径 0..1、相位）。
    fn bubbles_norm(self) -> [(f32, f32, f32); 3] {
        match self {
            Vessel::LeftBud | Vessel::RightBud => [(0.55, 0.018, 0.0), (0.68, 0.014, 0.37), (0.60, 0.012, 0.71)],
            Vessel::Case => [(0.35, 0.020, 0.0), (0.55, 0.016, 0.41), (0.72, 0.018, 0.73)],
        }
    }
    fn unit_size(self) -> (f32, f32) {
        match self {
            Vessel::LeftBud | Vessel::RightBud => (100.0, 140.0),
            Vessel::Case => (120.0, 96.0),
        }
    }

    fn y_range(self) -> (f32, f32) {
        match self {
            Vessel::LeftBud | Vessel::RightBud => (BUD_Y0, BUD_Y1),
            Vessel::Case => (CASE_Y0, CASE_Y1),
        }
    }

    fn sdf(self, ux: f32, uy: f32) -> f32 {
        match self {
            Vessel::LeftBud => sd_earbud(ux, uy, false),
            Vessel::RightBud => sd_earbud(ux, uy, true),
            Vessel::Case => sd_case(ux, uy),
        }
    }

    /// 玻璃壁厚（单位）。
    fn wall(self) -> f32 {
        match self {
            Vessel::LeftBud | Vessel::RightBud => 2.4,
            Vessel::Case => 3.2,
        }
    }

    /// 气泡（x、半径、相位偏移），只在充电时出现。
    fn bubbles(self) -> [(f32, f32, f32); 3] {
        match self {
            Vessel::LeftBud | Vessel::RightBud => [(69.5, 1.4, 0.0), (74.5, 1.1, 0.37), (72.0, 1.0, 0.71)],
            Vessel::Case => [(42.0, 1.9, 0.0), (61.0, 1.5, 0.41), (79.0, 1.7, 0.73)],
        }
    }

    /// 细节层：返回（轮廓色的 alpha，指示灯的颜色与 alpha，亮边的 alpha）。`x` 已按镜像还原。
    fn details(self, x: f32, uy: f32, px: f32, st: &LiquidStyle, charging: bool) -> (f32, (Rgba, f32), f32) {
        // 一条约 1px 宽的细线：距离场绝对值在 0.3px 以内
        let hair = |d: f32| (1.0 - (d.abs() / px - 0.3) / 0.7).clamp(0.0, 1.0);
        match self {
            Vessel::LeftBud | Vessel::RightBud => {
                // 耳塞套与导音管的接缝（只画在机身内部）
                let seam = hair(sd_circle(x, uy, TIP.0, TIP.1, TIP.2));
                // 导音管与头的接缝
                let neck = hair(sd_circle(x, uy, HEAD.0, HEAD.1, HEAD.2))
                    * (0.5 - sd_capsule(x, uy, NOZZLE.0, NOZZLE.1, NOZZLE.2, NOZZLE.3, NOZZLE.4) / px).clamp(0.0, 1.0);
                // 柄底的金属环
                let ring = (1.0 - (uy - 110.0).abs() / (px * 0.8)).clamp(0.0, 1.0);
                // 触控区：一颗细长的药丸
                let groove = hair(sd_capsule(x, uy, STEM_X, 70.0, STEM_X, 94.0, 3.0));
                let ink = st.outline[3] * (0.42 * seam + 0.22 * neck + 0.30 * ring + 0.22 * groove).min(0.6);
                (ink, (st.accent, 0.0), 0.0)
            }
            Vessel::Case => {
                // 盖缝 + 缝下的亮边
                let seam = (1.0 - (uy - 36.0).abs() / (px * 0.8)).clamp(0.0, 1.0);
                let bevel = (1.0 - (uy - 37.3).abs() / (px * 0.7)).clamp(0.0, 1.0) * 0.4;
                // 缝下的凹槽
                let dn = sd_capsule(x, uy, 52.0, 39.8, 68.0, 39.8, 1.9);
                let notch = (0.5 - dn / px).clamp(0.0, 1.0);
                let ink = st.outline[3] * (0.5 * seam + 0.10 * notch + 0.30 * hair(dn)).min(0.6);
                // 条形指示灯：充电时亮起并带一圈柔光
                let led = (0.5 - sd_capsule(x, uy, 56.5, 69.0, 63.5, 69.0, 1.7) / px).clamp(0.0, 1.0);
                if charging {
                    let halo = (1.0 - sd_circle(x, uy, 60.0, 69.0, 7.0) / 7.0).clamp(0.0, 1.0);
                    (ink, (brighten(st.accent, 0.35), (led * 0.95).max(halo * halo * 0.22)), bevel)
                } else {
                    (ink, (st.outline, led * 0.45), bevel)
                }
            }
        }
    }
}

// ── 应用 / 托盘图标 ─────────────────────────────────────────────────────

/// 一对镜像耳机在 100×100 单位盒里的距离场。
///
/// 单只耳机字形在 16~32px 下读起来像字母「i」，所以图标用**一对**：
/// 两只耳塞并排、耳柄朝内，这是耳机最通行的图形语言。`BOLD` 把轮廓略微加粗，小尺寸下更稳。
fn sd_bud_pair(gx: f32, gy: f32) -> f32 {
    const K: f32 = 0.42; // 单只耳机缩放
    const X0: f32 = 4.0; // 左耳的左边界
    const Y0: f32 = 20.8; // 垂直居中
    const BOLD: f32 = 0.9;
    let ly = (gy - Y0) / K;
    if !(0.0..=140.0).contains(&ly) {
        return 1e3;
    }
    // 左耳：原样
    let lx = (gx - X0) / K;
    let dl = if (0.0..=100.0).contains(&lx) {
        sd_earbud(lx, ly, false)
    } else {
        1e3
    };
    // 右耳：关于 x=50 镜像
    let rx = (100.0 - gx - X0) / K;
    let dr = if (0.0..=100.0).contains(&rx) {
        sd_earbud(rx, ly, false)
    } else {
        1e3
    };
    dl.min(dr) * K - BOLD
}

/// 圆角方块 + 一对耳机字形。`size` 为正方形边长。
///
/// `bg_top` / `bg_bottom` 上下渐变底色，`glyph` 为字形颜色。
pub fn render_app_icon(size: u32, bg_top: Rgba, bg_bottom: Rgba, glyph: Rgba) -> Vec<u8> {
    let mut canvas = Canvas::new(size, size);
    let px = 100.0 / size as f32;

    canvas.shade(100.0, 100.0, |ux, uy| {
        let cov = (0.5 - sd_rrect(ux, uy, 50.0, 50.0, 48.0, 48.0, 25.0) / px).clamp(0.0, 1.0);
        if cov <= 0.0 {
            return [0.0; 4];
        }
        let t = (uy / 100.0).clamp(0.0, 1.0);
        let mut col = mix(bg_top, bg_bottom, t);

        // 左上角一道柔光、底部一点内阴影，让方块有厚度
        let glow = (1.0 - sd_circle(ux, uy, 26.0, 18.0, 50.0) / 50.0).clamp(0.0, 1.0);
        col = over(col, [1.0, 1.0, 1.0, 1.0], glow * glow * 0.18);
        col = tint(col, -0.10 * ((t - 0.6) / 0.4).clamp(0.0, 1.0));

        // 耳机字形：先落一层很淡的投影，再画本体
        let shadow = (0.5 - sd_bud_pair(ux, uy - 2.2) / px).clamp(0.0, 1.0);
        col = over(col, [0.0, 0.0, 0.0, 1.0], shadow * 0.20);
        col = over(col, glyph, (0.5 - sd_bud_pair(ux, uy) / px).clamp(0.0, 1.0));
        [col[0], col[1], col[2], col[3] * cov]
    });

    canvas.into_bytes()
}

// ── 颜色工具 ────────────────────────────────────────────────────────────

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

/// 直线 alpha 的 over 合成（用于单像素内多层叠加）。
fn over(dst: Rgba, src: Rgba, a: f32) -> Rgba {
    if a <= 0.0 {
        return dst;
    }
    let out_a = a + dst[3] * (1.0 - a);
    if out_a <= 1e-5 {
        return [0.0; 4];
    }
    let mut out = [0.0; 4];
    for i in 0..3 {
        out[i] = (src[i] * a + dst[i] * dst[3] * (1.0 - a)) / out_a;
    }
    out[3] = out_a;
    out
}

/// `k > 0` 向白提亮，`k < 0` 压暗（alpha 不变）。
fn tint(c: Rgba, k: f32) -> Rgba {
    let f = if k >= 0.0 { 1.0 } else { 1.0 + k };
    [c[0] * f + k.max(0.0), c[1] * f + k.max(0.0), c[2] * f + k.max(0.0), c[3]]
}

fn darken(c: Rgba, k: f32) -> Rgba {
    [c[0] * (1.0 - k), c[1] * (1.0 - k), c[2] * (1.0 - k), c[3]]
}

fn brighten(c: Rgba, k: f32) -> Rgba {
    [
        c[0] + (1.0 - c[0]) * k,
        c[1] + (1.0 - c[1]) * k,
        c[2] + (1.0 - c[2]) * k,
        c[3],
    ]
}

/// 液体本体：液面处浅、盒底深。`t` 是液面往下的深度比例 0..1。
fn liquid_body(liquid: Rgba, t: f32) -> Rgba {
    let mut c = mix(brighten(liquid, 0.10), darken(liquid, 0.28), t);
    c[3] = 0.96;
    c
}

/// 把 `0xRRGGBB` 转成 `0..1` 的 Rgba。
pub fn rgb(hex: u32, alpha: f32) -> Rgba {
    [
        ((hex >> 16) & 0xFF) as f32 / 255.0,
        ((hex >> 8) & 0xFF) as f32 / 255.0,
        (hex & 0xFF) as f32 / 255.0,
        alpha,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(liquid: u32) -> LiquidStyle {
        LiquidStyle {
            glass: rgb(0x000000, 0.06),
            outline: rgb(0x000000, 0.4),
            liquid: rgb(liquid, 1.0),
            surface: rgb(0xFFFFFF, 1.0),
            spec: rgb(0xFFFFFF, 1.0),
            accent: rgb(0x2563EB, 1.0),
        }
    }

    fn at(bytes: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
    }

    #[test]
    fn earbud_raster_has_content() {
        let (bytes, w, h) = render_vessel(Vessel::LeftBud, 140, 0.5, 0.0, false, &style(0x10B981));
        assert_eq!(bytes.len(), (w * h * 4) as usize);
        // 头部中心（63, 39）应该在形状内且有颜色
        let p = at(&bytes, w, 63, 39);
        assert!(p[3] > 0, "头部中心应为不透明");
    }

    #[test]
    fn full_level_reaches_top() {
        let (bytes, w, h) = render_vessel(Vessel::Case, 96, 1.0, 0.0, false, &style(0x10B981));
        // 满电时盒身中部应是液体色（绿）
        let p = at(&bytes, w, w / 2, h / 2);
        assert!(p[1] > p[0], "满电时绿色应占优");
    }

    #[test]
    fn empty_level_stays_clear() {
        let (bytes, w, h) = render_vessel(Vessel::Case, 96, 0.0, 0.0, false, &style(0x10B981));
        // 空电时盒身中部只有一层很淡的玻璃
        let p = at(&bytes, w, w / 2, h / 2);
        assert!(p[3] < 40, "空电时中部应接近透明，实际 {:?}", p);
    }

    #[test]
    fn app_icon_is_square_and_filled() {
        let bytes = render_app_icon(64, rgb(0x2563EB, 1.0), rgb(0x1E40AF, 1.0), rgb(0xFFFFFF, 1.0));
        assert_eq!(bytes.len(), 64 * 64 * 4);
        assert!(at(&bytes, 64, 32, 32)[3] > 200);
    }

    #[test]
    fn app_icon_has_two_glyphs() {
        // 一对耳机：左右两侧都应有字形（比背景更亮），中间空隙应是背景色。
        let bytes = render_app_icon(128, rgb(0x102040, 1.0), rgb(0x101020, 1.0), rgb(0xFFFFFF, 1.0));
        // 两只耳机的头部中心在图标单位 (30.5, 37.2) / (69.5, 37.2)
        let left = at(&bytes, 128, 39, 48);
        let right = at(&bytes, 128, 89, 48);
        let mid = at(&bytes, 128, 64, 64);
        assert!(left[0] > 200, "左侧应是白色字形，实际 {:?}", left);
        assert!(right[0] > 200, "右侧应是白色字形，实际 {:?}", right);
        assert!(mid[0] < 80, "中间应是深色背景，实际 {:?}", mid);
    }

    #[test]
    fn mirror_flips_shape() {
        // 左右镜像后，轮廓距离场应当镜像对称
        let a = sd_earbud(30.0, 60.0, false);
        let b = sd_earbud(70.0, 60.0, true);
        assert!((a - b).abs() < 1e-3);
    }
}

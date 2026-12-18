//! AI 生成的耳机 / 充电盒剪影蒙版（由 `buds/make_blue_art.py` 从 AI 原图提取）。
//!
//! 蒙版是 8 位灰度（0=外, 255=内），由 `art.rs` 用于「液位容器」的轮廓。
//! 耳机：89×140；充电盒：143×140。右耳直接水平镜像左耳。

pub const EARBUD_W: u32 = 89;
pub const EARBUD_H: u32 = 140;
pub const CASE_W: u32 = 143;
pub const CASE_H: u32 = 140;

/// 左耳剪影蒙版（89×140，u8 0..255）。
pub static EARBUD: &[u8] = include_bytes!("../assets/earbud_mask.bin");
/// 充电盒剪影蒙版（143×140，u8 0..255）。
pub static CASE: &[u8] = include_bytes!("../assets/case_mask.bin");

/// 透明背景的蓝色耳机 PNG 的原始 RGBA（256×256，由 `icon256.rgba` 嵌入）。
pub const ICON_SIZE: u32 = 256;
pub static ICON_RGBA: &[u8] = include_bytes!("../assets/icon256.rgba");
/// 托盘图标（32×32 RGBA，透明背景）。
pub const TRAY_SIZE: u32 = 32;
pub static TRAY_RGBA: &[u8] = include_bytes!("../assets/tray32.rgba");

/// 在单位坐标 `(ux, uy)`（0..1 的归一化包围盒）处采样蒙版，返回 0..1 的覆盖率。
pub fn sample(mask: &[u8], w: u32, h: u32, ux: f32, uy: f32) -> f32 {
    if ux < 0.0 || ux > 1.0 || uy < 0.0 || uy > 1.0 {
        return 0.0;
    }
    let x = (ux * w as f32).clamp(0.0, (w - 1) as f32);
    let y = (uy * h as f32).clamp(0.0, (h - 1) as f32);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let at = |xx: u32, yy: u32| -> f32 {
        mask[(yy * w + xx) as usize] as f32 / 255.0
    };
    let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
    let bot = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
    top * (1.0 - fy) + bot * fy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_have_expected_sizes() {
        assert_eq!(EARBUD.len(), (EARBUD_W * EARBUD_H) as usize);
        assert_eq!(CASE.len(), (CASE_W * CASE_H) as usize);
        assert_eq!(ICON_RGBA.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert_eq!(TRAY_RGBA.len(), (TRAY_SIZE * TRAY_SIZE * 4) as usize);
    }

    #[test]
    fn masks_have_content() {
        let solid = |m: &[u8]| m.iter().filter(|&&v| v > 128).count();
        assert!(solid(EARBUD) > 2000, "earbud mask should have a body");
        assert!(solid(CASE) > 4000, "case mask should have a body");
    }
}

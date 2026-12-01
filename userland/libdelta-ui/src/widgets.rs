//! Shared visual building blocks for `.hsapp` applications: the starfield wallpaper that frosted
//! panels blur over, a mouse-friendly horizontal slider, and pointer hit-testing helpers.

use crate::fx::{ArcSharpStyle, Rect};
use crate::gfx::{
    ACCENT_AMBER, ACCENT_YELLOW, APP_W, BAR_H, BORDER, Canvas, MUTED, PANEL_ALT, TEXT,
};

/// Height of the fixed app layout area that apps center inside larger resolutions.
pub const APP_LAYOUT_H: i32 = 446;

/// Origin offset used by fixed `640`-wide app layouts centered below the Topbar.
pub fn app_origin(width: usize, height: usize) -> (i32, i32) {
    let ox = (width as i32 - APP_W as i32) / 2;
    let oy = BAR_H as i32 + ((height as i32 - BAR_H as i32 - APP_LAYOUT_H).max(0)) / 2;
    (ox, oy)
}

/// Converts screen pointer coordinates into app-local layout coordinates.
pub fn to_app_local(width: usize, height: usize, x: i32, y: i32) -> (i32, i32) {
    let (ox, oy) = app_origin(width, height);
    (x - ox, y - oy)
}

/// Draws the Hollow Star starfield wallpaper over the whole canvas (origin is reset to `0,0`).
pub fn draw_wallpaper(c: &mut Canvas) {
    c.set_origin(0, 0);
    let w = c.width as i32;
    let h = c.height as i32;

    c.fill_gradient_v(0, 0, w, h / 2, 0x000A_0F1D, 0x0015_2038);
    c.fill_gradient_v(0, h / 2, w, h - h / 2, 0x0015_2038, 0x001D_2A44);

    c.fill_rect_alpha(w / 2 - 140, 48, 280, 96, 0x002B_2418, 42);
    c.fill_rect_alpha(12, h - 108, 280, 88, 0x0022_3354, 48);

    const STARS: [(u16, u16, u8); 28] = [
        (42, 64, 1),
        (110, 148, 2),
        (165, 88, 1),
        (214, 198, 2),
        (272, 120, 1),
        (340, 260, 2),
        (418, 92, 1),
        (486, 174, 2),
        (542, 74, 1),
        (590, 132, 2),
        (76, 290, 1),
        (144, 342, 2),
        (230, 312, 1),
        (308, 368, 2),
        (456, 284, 1),
        (518, 326, 2),
        (580, 240, 1),
        (612, 360, 2),
        (92, 210, 1),
        (380, 200, 1),
        (492, 68, 2),
        (28, 380, 1),
        (264, 250, 2),
        (402, 355, 1),
        (555, 395, 2),
        (190, 62, 1),
        (356, 140, 2),
        (444, 215, 1),
    ];
    for &(sx, sy, kind) in &STARS {
        let px = ((i32::from(sx) * w) / 640).clamp(4, w - 5);
        let py = ((i32::from(sy) * h) / 480).clamp(BAR_H as i32 + 6, h - 18);
        let col = if kind == 2 { ACCENT_AMBER } else { TEXT };
        c.put_px_alpha(px, py, col, if kind == 2 { 110 } else { 80 });
        if kind == 2 {
            c.put_px_alpha(px + 1, py, col, 45);
            c.put_px_alpha(px, py + 1, col, 45);
        }
    }

    c.draw_arc_star(w / 2, h / 2 + 12, 64, 0x0024_304A, 0x002D_384E);
}

/// Horizontal slider track geometry (`value` in `0..=max`), drawn and hit-tested identically.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slider {
    pub rect: Rect,
    pub max: u32,
}

impl Slider {
    pub const fn new(x: i32, y: i32, w: i32, max: u32) -> Self {
        Self {
            rect: Rect::new(x, y, w, 14),
            max,
        }
    }

    /// Value under local point `(x, y)` (generous vertical hit area), if any.
    pub fn value_at(&self, x: i32, y: i32) -> Option<u32> {
        let r = self.rect;
        if y < r.y - 8 || y >= r.y + r.h + 8 || x < r.x - 8 || x >= r.x + r.w + 8 {
            return None;
        }
        let rel = (x - r.x).clamp(0, r.w) as u32;
        let w = r.w.max(1) as u32;
        Some((rel * self.max + w / 2) / w)
    }

    /// Draws the track, filled portion, ticks and knob for `value`.
    pub fn draw(&self, c: &mut Canvas, value: u32, active: bool) {
        let r = self.rect;
        let ty = r.y + r.h / 2 - 2;
        c.fill_rect(r.x, ty, r.w, 4, BORDER);
        let v = value.min(self.max);
        let fill = (r.w as u32 * v).checked_div(self.max).unwrap_or(0) as i32;
        if fill > 0 {
            c.fill_gradient_h(r.x, ty, fill, 4, ACCENT_YELLOW, ACCENT_AMBER);
        }
        if self.max <= 20 {
            for t in 0..=self.max {
                let tx = r.x + (r.w as u32 * t / self.max.max(1)) as i32;
                c.fill_rect(tx, ty + 6, 1, 3, MUTED);
            }
        }
        let kx = r.x + fill - 6;
        c.draw_arc_box(
            kx,
            r.y,
            12,
            r.h,
            ArcSharpStyle::pda_tile(),
            if active { ACCENT_YELLOW } else { PANEL_ALT },
            ACCENT_AMBER,
            ACCENT_AMBER,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_value_mapping() {
        let s = Slider::new(100, 50, 160, 8);
        assert_eq!(s.value_at(100, 55), Some(0));
        assert_eq!(s.value_at(260, 55), Some(8));
        assert_eq!(s.value_at(180, 55), Some(4));
        assert_eq!(s.value_at(266, 55), Some(8));
        assert_eq!(s.value_at(300, 55), None);
        assert_eq!(s.value_at(180, 100), None);
    }

    #[test]
    fn app_origin_centers_layout() {
        assert_eq!(app_origin(640, 480), (0, 32));
        assert_eq!(app_origin(1280, 720), (320, 30 + (720 - 30 - 446) / 2));
        assert_eq!(to_app_local(640, 480, 10, 40), (10, 8));
    }
}

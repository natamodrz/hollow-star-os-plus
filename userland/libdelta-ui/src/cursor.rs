//! Software mouse cursor (save-under sprite) and pointer position tracking for the compositor.
//!
//! The compositor owns a single [`PointerTracker`] that turns `svc.kbd` [`PointerPacket`]s
//! (relative mice or absolute tablets) into a clamped screen position plus button edges, and a
//! [`CursorSprite`] that draws the arrow on top of the composited frame while remembering the
//! pixels underneath so it can move without re-compositing the whole scene.

use crate::delta_abi::{POINTER_ABS_MAX, POINTER_FLAG_ABSOLUTE, PointerPacket};
use crate::gfx::Canvas;

pub const CURSOR_W: usize = 12;
pub const CURSOR_H: usize = 18;

const OUTLINE: u32 = 0x0005_0811;
const FILL: u32 = 0x00F4_F1E8;
const TIP: u32 = 0x00F5_C542;

/// Arrow bitmap: `#` outline, `o` body, `.` transparent. Hotspot = `(0, 0)`.
///
/// The body is shaded diagonally: it stays the fill colour in the top-left and fades into the
/// tip colour towards the bottom band and tail (see [`shade_index`]).
const SHAPE: [&[u8; CURSOR_W]; CURSOR_H] = [
    b"#...........",
    b"##..........",
    b"#o#.........",
    b"#oo#........",
    b"#ooo#.......",
    b"#oooo#......",
    b"#ooooo#.....",
    b"#oooooo#....",
    b"#ooooooo#...",
    b"#oooooooo#..",
    b"#ooooooooo#.",
    b"#oooooo#####",
    b"#ooo#oo#....",
    b"#oo##oo#....",
    b"#o#..#oo#...",
    b"##...#oo#...",
    b"......#oo#..",
    b"......####..",
];

/// Number of colour steps in the fill → tip fade.
const SHADES: usize = 9;
/// `row + col` at which the fade starts (everything above-left of it is pure fill).
const FADE_START: usize = 12;

/// Gradient step of the body pixel at `(row, col)`: `0` = fill … `SHADES - 1` = tip.
const fn shade_index(row: usize, col: usize) -> usize {
    let d = row + col;
    if d <= FADE_START {
        0
    } else if d - FADE_START >= SHADES - 1 {
        SHADES - 1
    } else {
        d - FADE_START
    }
}

/// Linear blend of two `0x00RRGGBB` colours, `num / den` of the way from `a` to `b`.
fn blend(a: u32, b: u32, num: u32, den: u32) -> u32 {
    let mut out = 0;
    for shift in [0, 8, 16] {
        let ca = (a >> shift) & 0xFF;
        let cb = (b >> shift) & 0xFF;
        let c = (ca * (den - num) + cb * num) / den;
        out |= c << shift;
    }
    out
}

/// Fill → tip colour ramp used for the body.
fn shade_ramp(fill: u32, tip: u32) -> [u32; SHADES] {
    let mut ramp = [fill; SHADES];
    for (i, c) in ramp.iter_mut().enumerate() {
        *c = blend(fill, tip, i as u32, (SHADES - 1) as u32);
    }
    ramp
}

/// Software cursor with a save-under buffer.
pub struct CursorSprite {
    saved: [u32; CURSOR_W * CURSOR_H],
    drawn_at: Option<(i32, i32)>,
    outline: u32,
    /// Body colours from fill (`[0]`) to tip (`[SHADES - 1]`).
    ramp: [u32; SHADES],
}

impl Default for CursorSprite {
    fn default() -> Self {
        Self::new()
    }
}

impl CursorSprite {
    pub fn new() -> Self {
        Self {
            saved: [0; CURSOR_W * CURSOR_H],
            drawn_at: None,
            outline: OUTLINE,
            ramp: shade_ramp(FILL, TIP),
        }
    }

    /// Sets the `(outline, fill, tip)` colours used from the next [`Self::draw`]
    /// (see `theme::cursor_colors`).
    pub fn set_colors(&mut self, colors: (u32, u32, u32)) {
        let (outline, fill, tip) = colors;
        self.outline = outline;
        self.ramp = shade_ramp(fill, tip);
    }

    /// Screen rectangle `(x, y, w, h)` covered by the drawn cursor, if any.
    pub fn bounds(&self) -> Option<(i32, i32, i32, i32)> {
        self.drawn_at
            .map(|(x, y)| (x, y, CURSOR_W as i32, CURSOR_H as i32))
    }

    /// Whether the cursor is currently painted on the canvas.
    pub fn is_drawn(&self) -> bool {
        self.drawn_at.is_some()
    }

    /// Forgets the saved pixels without restoring them (the canvas was replaced or fully redrawn).
    pub fn forget(&mut self) {
        self.drawn_at = None;
    }

    /// Restores the pixels covered by the cursor (no-op if it is not drawn).
    pub fn erase(&mut self, c: &mut Canvas) {
        let Some((x0, y0)) = self.drawn_at.take() else {
            return;
        };
        let (w, h) = (c.width as i32, c.height as i32);
        let px = c.pixels_mut();
        for (row, line) in SHAPE.iter().enumerate() {
            let y = y0 + row as i32;
            if y < 0 || y >= h {
                continue;
            }
            for (col, &b) in line.iter().enumerate() {
                let x = x0 + col as i32;
                if b == b'.' || x < 0 || x >= w {
                    continue;
                }
                px[(y * w + x) as usize] = self.saved[row * CURSOR_W + col];
            }
        }
    }

    /// Saves the pixels under `(x, y)` and paints the arrow there (erasing any previous copy).
    pub fn draw(&mut self, c: &mut Canvas, x0: i32, y0: i32) {
        self.erase(c);
        let (w, h) = (c.width as i32, c.height as i32);
        let px = c.pixels_mut();
        for (row, line) in SHAPE.iter().enumerate() {
            let y = y0 + row as i32;
            if y < 0 || y >= h {
                continue;
            }
            for (col, &b) in line.iter().enumerate() {
                let x = x0 + col as i32;
                if b == b'.' || x < 0 || x >= w {
                    continue;
                }
                let idx = (y * w + x) as usize;
                self.saved[row * CURSOR_W + col] = px[idx];
                px[idx] = if b == b'#' {
                    self.outline
                } else {
                    self.ramp[shade_index(row, col)]
                };
            }
        }
        self.drawn_at = Some((x0, y0));
    }
}

/// Result of applying one pointer report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerUpdate {
    pub moved: bool,
    /// Buttons that went down in this report.
    pub pressed: u8,
    /// Buttons that went up in this report.
    pub released: u8,
    pub wheel: i8,
}

/// Clamped on-screen pointer position and button state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerTracker {
    pub x: i32,
    pub y: i32,
    pub buttons: u8,
}

impl PointerTracker {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y, buttons: 0 }
    }

    /// Applies one `svc.kbd` report for a `width x height` screen.
    pub fn apply(&mut self, p: &PointerPacket, width: usize, height: usize) -> PointerUpdate {
        let max_x = (width as i32 - 1).max(0);
        let max_y = (height as i32 - 1).max(0);
        let (nx, ny) = if p.flags & POINTER_FLAG_ABSOLUTE != 0 {
            (
                (i32::from(p.x).clamp(0, POINTER_ABS_MAX) * max_x) / POINTER_ABS_MAX,
                (i32::from(p.y).clamp(0, POINTER_ABS_MAX) * max_y) / POINTER_ABS_MAX,
            )
        } else {
            (
                (self.x + accelerate(i32::from(p.x))).clamp(0, max_x),
                (self.y + accelerate(i32::from(p.y))).clamp(0, max_y),
            )
        };
        let moved = (nx, ny) != (self.x, self.y);
        self.x = nx;
        self.y = ny;
        let pressed = p.buttons & !self.buttons;
        let released = self.buttons & !p.buttons;
        self.buttons = p.buttons;
        PointerUpdate {
            moved,
            pressed,
            released,
            wheel: p.wheel,
        }
    }
}

/// Simple two-step pointer acceleration for relative mice.
fn accelerate(d: i32) -> i32 {
    if d.abs() > 6 { d * 2 } else { d }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delta_abi::{POINTER_FLAG_PRESENT, POINTER_FLAG_REPORT, pointer_btn};

    fn rel(x: i16, y: i16, buttons: u8) -> PointerPacket {
        PointerPacket {
            x,
            y,
            wheel: 0,
            buttons,
            flags: POINTER_FLAG_PRESENT | POINTER_FLAG_REPORT,
            _pad: 0,
        }
    }

    #[test]
    fn relative_motion_is_clamped_and_accelerated() {
        let mut t = PointerTracker::new(10, 10);
        let u = t.apply(&rel(3, -2, 0), 640, 480);
        assert!(u.moved);
        assert_eq!((t.x, t.y), (13, 8));
        t.apply(&rel(10, 0, 0), 640, 480);
        assert_eq!(t.x, 33);
        t.apply(&rel(-127, -127, 0), 640, 480);
        assert_eq!((t.x, t.y), (0, 0));
        let u = t.apply(&rel(-1, -1, 0), 640, 480);
        assert!(!u.moved);
    }

    #[test]
    fn absolute_motion_scales_to_screen() {
        let mut t = PointerTracker::new(0, 0);
        let mut p = rel(POINTER_ABS_MAX as i16, (POINTER_ABS_MAX / 2) as i16, 0);
        p.flags |= POINTER_FLAG_ABSOLUTE;
        t.apply(&p, 800, 600);
        assert_eq!((t.x, t.y), (799, 299));
    }

    #[test]
    fn button_edges() {
        let mut t = PointerTracker::new(0, 0);
        let u = t.apply(&rel(0, 0, pointer_btn::LEFT), 640, 480);
        assert_eq!((u.pressed, u.released), (pointer_btn::LEFT, 0));
        let u = t.apply(&rel(0, 0, pointer_btn::LEFT | pointer_btn::RIGHT), 640, 480);
        assert_eq!((u.pressed, u.released), (pointer_btn::RIGHT, 0));
        let u = t.apply(&rel(0, 0, 0), 640, 480);
        assert_eq!(
            (u.pressed, u.released),
            (0, pointer_btn::LEFT | pointer_btn::RIGHT)
        );
    }

    #[test]
    fn sprite_save_under_roundtrip() {
        extern crate std;
        let buf: &'static mut [u32] = std::vec![0x0012_3456u32; 32 * 32].leak();
        // SAFETY: `buf` is a leaked (`'static`) allocation of 32 * 32 writable `u32` pixels.
        let mut canvas = unsafe { Canvas::from_shm(buf.as_mut_ptr() as usize, 32, 32) };
        let mut s = CursorSprite::new();
        s.draw(&mut canvas, 25, 20); // partially clipped at right/bottom edge
        assert!(s.is_drawn());
        assert_eq!(canvas.pixels()[20 * 32 + 25], OUTLINE);
        s.draw(&mut canvas, 2, 2);
        assert_eq!(canvas.pixels()[20 * 32 + 25], 0x0012_3456);
        s.erase(&mut canvas);
        assert!(canvas.pixels().iter().all(|&p| p == 0x0012_3456));
    }

    #[test]
    fn body_fades_from_fill_to_tip() {
        let ramp = shade_ramp(FILL, TIP);
        assert_eq!(ramp[0], FILL);
        assert_eq!(ramp[SHADES - 1], TIP);
        // Top-left of the body stays pure fill; the tail ends in the full tip colour.
        assert_eq!(shade_index(2, 1), 0);
        assert_eq!(shade_index(10, 1), 0);
        assert_eq!(shade_index(16, 8), SHADES - 1);
        // The band fades left → right.
        assert!(shade_index(11, 1) < shade_index(11, 6));
        // Every body pixel maps into the ramp.
        for (row, line) in SHAPE.iter().enumerate() {
            for (col, &b) in line.iter().enumerate() {
                if b == b'o' {
                    assert!(shade_index(row, col) < SHADES);
                }
            }
        }
    }
}

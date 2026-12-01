//! Rich, colorful, depth-shaded icons (`32x32` squircles + Topbar telemetry glyphs + `3x3` Launcher).

use crate::fx::{ArcSharpStyle, CornerStyle, Rect, draw_soft_shadow, lerp_color};
use crate::gfx::{
    ACCENT_AMBER, ACCENT_YELLOW, BORDER, CYAN, Canvas, MUTED, OK_GREEN, PANEL_ALT, TEXT, WARN_RED,
};

#[derive(Clone, Copy)]
pub enum IconKind {
    SysInfo,
    Notes,
    Files,
    Media,
    Calc,
    Games,
    Settings,
    Hsapp,
    Terminal,
    Setup,
    Shell,
}

struct IconTheme {
    bg_top: u32,
    bg_bot: u32,
    rim_a: u32,
    rim_b: u32,
    glyph_primary: u32,
    glyph_secondary: u32,
}

const fn theme_for(kind: IconKind) -> IconTheme {
    match kind {
        IconKind::Terminal => IconTheme {
            bg_top: 0x0016_302E,
            bg_bot: 0x000B_151C,
            rim_a: 0x003F_B950,
            rim_b: 0x001E_6053,
            glyph_primary: 0x006E_E7B7,
            glyph_secondary: ACCENT_YELLOW,
        },
        IconKind::SysInfo => IconTheme {
            bg_top: 0x001B_5E7A,
            bg_bot: 0x0010_2D47,
            rim_a: 0x005C_E1E6,
            rim_b: 0x0026_6B8A,
            glyph_primary: 0x00E0_F7FA,
            glyph_secondary: ACCENT_AMBER,
        },
        IconKind::Notes => IconTheme {
            bg_top: 0x00F6_E9C8,
            bg_bot: 0x00D8_C59A,
            rim_a: 0x00FF_D166,
            rim_b: 0x00B8_8420,
            glyph_primary: 0x0034_4158,
            glyph_secondary: 0x00D9_7706,
        },
        IconKind::Files => IconTheme {
            bg_top: 0x002D_7CF6,
            bg_bot: 0x0015_4396,
            rim_a: 0x007C_B7FF,
            rim_b: 0x0022_53AD,
            glyph_primary: 0x00FF_D166,
            glyph_secondary: 0x00ED_F2FA,
        },
        IconKind::Media => IconTheme {
            bg_top: 0x007B_32A8,
            bg_bot: 0x002C_1854,
            rim_a: 0x00C7_7DFF,
            rim_b: 0x006A_2C91,
            glyph_primary: 0x00FF_D166,
            glyph_secondary: 0x00F4_B41A,
        },
        IconKind::Calc => IconTheme {
            bg_top: 0x003B_4B6B,
            bg_bot: 0x001B_2436,
            rim_a: 0x0071_88B3,
            rim_b: 0x0034_425E,
            glyph_primary: 0x005C_E1E6,
            glyph_secondary: ACCENT_YELLOW,
        },
        IconKind::Games => IconTheme {
            bg_top: 0x00C9_3B68,
            bg_bot: 0x004F_1A47,
            rim_a: 0x00FF_759F,
            rim_b: 0x008A_2554,
            glyph_primary: 0x00ED_F2FA,
            glyph_secondary: ACCENT_AMBER,
        },
        IconKind::Settings => IconTheme {
            bg_top: 0x0053_6380,
            bg_bot: 0x0025_3044,
            rim_a: 0x0094_A3B8,
            rim_b: 0x003E_4B66,
            glyph_primary: 0x00E2_E8F0,
            glyph_secondary: ACCENT_YELLOW,
        },
        IconKind::Hsapp => IconTheme {
            bg_top: 0x0025_3152,
            bg_bot: 0x0012_1829,
            rim_a: ACCENT_AMBER,
            rim_b: 0x009E_6E0A,
            glyph_primary: ACCENT_YELLOW,
            glyph_secondary: ACCENT_AMBER,
        },
        IconKind::Setup => IconTheme {
            bg_top: 0x0028_5E8A,
            bg_bot: 0x0018_2948,
            rim_a: 0x005C_E1E6,
            rim_b: ACCENT_YELLOW,
            glyph_primary: ACCENT_AMBER,
            glyph_secondary: CYAN,
        },
        IconKind::Shell => IconTheme {
            bg_top: 0x002A_344B,
            bg_bot: 0x0012_1724,
            rim_a: 0x005C_E1E6,
            rim_b: 0x0038_4766,
            glyph_primary: CYAN,
            glyph_secondary: ACCENT_YELLOW,
        },
    }
}

const SQUIRCLE: ArcSharpStyle = ArcSharpStyle {
    top_left: CornerStyle::Rounded(8),
    top_right: CornerStyle::Rounded(8),
    bottom_right: CornerStyle::Rounded(8),
    bottom_left: CornerStyle::Rounded(8),
};

/// Draws a colorful, shaded `32x32` icon with drop shadow, vertical gradient depth, specular
/// top highlight, and multi-tone foreground artwork.
pub fn draw_rich_icon(c: &mut Canvas, x: i32, y: i32, size: i32, kind: IconKind, focused: bool) {
    let s = size.max(24);
    let t = theme_for(kind);
    let (ox, oy) = c.origin();
    let w = c.width;
    let h = c.height;
    draw_soft_shadow(
        c.pixels_mut(),
        w,
        h,
        Rect::new(x + ox, y + oy, s, s),
        SQUIRCLE,
        if focused { 4 } else { 2 },
        if focused { 115 } else { 75 },
    );

    let (b0, b1) = if focused {
        (ACCENT_AMBER, ACCENT_YELLOW)
    } else {
        (t.rim_a, t.rim_b)
    };
    c.draw_shaded_box(x, y, s, s, SQUIRCLE, t.bg_top, t.bg_bot, b0, b1);

    // Subtle upper glass sheen for realism and depth.
    c.fill_rect_alpha(x + 4, y + 2, s - 8, 3, 0x00FF_FFFF, 34);

    let cx = x + s / 2;
    let cy = y + s / 2;

    match kind {
        IconKind::Terminal => {
            c.fill_rect(x + 5, y + 6, s - 10, 3, 0x0024_4D46);
            c.fill_rect(x + 6, y + 7, 2, 2, 0x00FF_5F56);
            c.fill_rect(x + 10, y + 7, 2, 2, 0x00FF_BD2E);
            c.fill_rect(x + 14, y + 7, 2, 2, 0x0027_C93F);
            // `>` chevron + `_` cursor
            c.draw_line(x + 8, y + 13, x + 13, y + 17, t.glyph_primary);
            c.draw_line(x + 8, y + 21, x + 13, y + 17, t.glyph_primary);
            c.draw_line(x + 8, y + 14, x + 12, y + 17, t.glyph_primary);
            c.draw_line(x + 8, y + 20, x + 12, y + 17, t.glyph_primary);
            c.fill_rect(x + 16, y + 20, 8, 3, t.glyph_secondary);
        }
        IconKind::SysInfo => {
            c.draw_box(x + 8, y + 8, s - 16, s - 16, 0x0013_3A56, CYAN);
            for i in 0..3 {
                let p = x + 11 + i * 4;
                c.fill_rect(p, y + 5, 2, 3, t.glyph_secondary);
                c.fill_rect(p, y + s - 8, 2, 3, t.glyph_secondary);
                let py = y + 11 + i * 4;
                c.fill_rect(x + 5, py, 3, 2, t.glyph_secondary);
                c.fill_rect(x + s - 8, py, 3, 2, t.glyph_secondary);
            }
            c.fill_gradient_v(x + 11, y + 11, s - 22, s - 22, 0x005C_E1E6, 0x0022_74A5);
            c.fill_rect(cx - 2, cy - 2, 4, 4, TEXT);
        }
        IconKind::Notes => {
            c.fill_gradient_h(x + 3, y + 3, s - 6, 7, 0x00D9_7706, 0x00F4_B41A);
            for row in 0..3 {
                let ry = y + 14 + row * 5;
                c.fill_rect(
                    x + 6,
                    ry,
                    s - 12,
                    2,
                    lerp_color(t.bg_bot, t.glyph_primary, 130),
                );
            }
            // Diagonal yellow pencil overlay with crisp tip
            c.draw_line(x + 18, y + 23, x + 26, y + 11, 0x00F4_B41A);
            c.draw_line(x + 19, y + 24, x + 27, y + 12, 0x00D9_7706);
            c.put_px(x + 17, y + 24, 0x001F_2937);
        }
        IconKind::Files => {
            // Layered amber back tab + crisp document peek + sky-blue front folder flap
            c.fill_rect(x + 5, y + 7, 10, 4, 0x00F4_B41A);
            c.fill_rect(x + 5, y + 9, s - 10, 5, 0x00D9_9212);
            c.fill_rect(x + 7, y + 10, s - 14, 4, 0x00ED_F2FA);
            c.fill_gradient_v(x + 4, y + 12, s - 8, s - 17, 0x004F_9BFF, 0x001D_56BD);
            c.fill_rect_alpha(x + 5, y + 13, s - 10, 2, 0x00FF_FFFF, 75);
        }
        IconKind::Media => {
            // Luminous vinyl / sound disc + bright amber note
            c.draw_shaded_box(
                x + 5,
                y + 5,
                s - 10,
                s - 10,
                ArcSharpStyle {
                    top_left: CornerStyle::Rounded(11),
                    top_right: CornerStyle::Rounded(11),
                    bottom_right: CornerStyle::Rounded(11),
                    bottom_left: CornerStyle::Rounded(11),
                },
                0x0024_1740,
                0x0014_0C29,
                0x00E0_AAFF,
                0x009D_4EDD,
            );
            c.fill_rect(cx - 3, y + 10, 3, 11, t.glyph_primary);
            c.fill_rect(cx, y + 9, 6, 3, t.glyph_secondary);
            c.fill_rect(cx - 6, y + 18, 5, 5, t.glyph_primary);
        }
        IconKind::Calc => {
            c.fill_gradient_v(x + 6, y + 5, s - 12, 7, 0x002B_9389, 0x0018_5E5B);
            for r in 0..3 {
                for col in 0..3 {
                    let bx = x + 6 + col * 7;
                    let by = y + 15 + r * 4;
                    let bcol = if r == 2 && col == 2 {
                        ACCENT_YELLOW
                    } else {
                        0x008A_99B8
                    };
                    c.fill_rect(bx, by, 5, 3, bcol);
                }
            }
        }
        IconKind::Games => {
            // D-pad + colorful arcade face buttons
            c.fill_rect(x + 5, y + 11, s - 10, 11, 0x0026_2E42);
            c.fill_rect(x + 8, y + 13, 3, 7, TEXT);
            c.fill_rect(x + 6, y + 15, 7, 3, TEXT);
            c.fill_rect(x + 19, y + 13, 3, 3, 0x00FF_5370);
            c.fill_rect(x + 22, y + 16, 3, 3, ACCENT_YELLOW);
            c.fill_rect(x + 16, y + 16, 3, 3, CYAN);
            c.fill_rect(x + 19, y + 18, 3, 3, OK_GREEN);
        }
        IconKind::Settings => {
            // Metallic gear with shaded core ring and golden center hub
            c.fill_rect(cx - 2, y + 5, 4, s - 10, t.glyph_primary);
            c.fill_rect(x + 5, cy - 2, s - 10, 4, t.glyph_primary);
            c.draw_shaded_box(
                x + 7,
                y + 7,
                s - 14,
                s - 14,
                ArcSharpStyle {
                    top_left: CornerStyle::Rounded(9),
                    top_right: CornerStyle::Rounded(9),
                    bottom_right: CornerStyle::Rounded(9),
                    bottom_left: CornerStyle::Rounded(9),
                },
                0x00E2_E8F0,
                0x0064_748B,
                0x00FF_FFFF,
                0x0033_4155,
            );
            c.fill_rect(cx - 3, cy - 3, 6, 6, t.glyph_secondary);
        }
        IconKind::Hsapp => {
            c.draw_arc_star(cx, cy, s / 2 - 5, ACCENT_YELLOW, ACCENT_AMBER);
        }
        IconKind::Setup => {
            c.draw_arc_star(cx, cy, s / 2 - 6, CYAN, ACCENT_AMBER);
            c.fill_rect(cx - 1, cy - 1, 3, 3, TEXT);
        }
        IconKind::Shell => {
            c.draw_rect(x + 5, y + 6, s - 10, s - 12, CYAN);
            c.fill_rect(x + 8, y + 11, 8, 2, ACCENT_YELLOW);
            c.fill_rect(x + 8, y + 16, 12, 2, TEXT);
            c.fill_rect(x + 8, y + 21, 6, 2, CYAN);
        }
    }
}

/// Legacy compatibility helper: draws a rich, depth-shaded `32x32` icon matching `focused` cue.
pub fn draw_icon_2x(canvas: &mut Canvas, x: i32, y: i32, kind: IconKind, color: u32) {
    let focused = color == ACCENT_YELLOW || color == ACCENT_AMBER;
    draw_rich_icon(canvas, x, y, 32, kind, focused);
}

/// Draws the Dock Start (`3 x 3` separated-cubes) icon.
pub fn draw_launcher_grid_icon(c: &mut Canvas, x: i32, y: i32, size: i32, focused: bool) {
    let s = size.max(24);
    let (ox, oy) = c.origin();
    let w = c.width;
    let h = c.height;
    draw_soft_shadow(
        c.pixels_mut(),
        w,
        h,
        Rect::new(x + ox, y + oy, s, s),
        SQUIRCLE,
        if focused { 4 } else { 2 },
        if focused { 115 } else { 75 },
    );

    let (b0, b1) = if focused {
        (ACCENT_AMBER, ACCENT_YELLOW)
    } else {
        (0x004E_6187, BORDER)
    };
    c.draw_shaded_box(x, y, s, s, SQUIRCLE, 0x0026_334D, 0x0014_1C2B, b0, b1);
    c.fill_rect_alpha(x + 4, y + 2, s - 8, 2, 0x00FF_FFFF, 36);

    // 3x3 separated rounded squares ("3 x 3 kostki oddzielone w kwadratach")
    let pad = 6;
    let gap = 2;
    let cube = ((s - pad * 2 - gap * 2) / 3).max(4);
    let start_x = x + (s - (cube * 3 + gap * 2)) / 2;
    let start_y = y + (s - (cube * 3 + gap * 2)) / 2;

    for row in 0..3 {
        for col in 0..3 {
            let cx = start_x + col * (cube + gap);
            let cy = start_y + row * (cube + gap);
            let top_col = if (row + col) % 2 == 0 {
                ACCENT_AMBER
            } else if focused {
                ACCENT_YELLOW
            } else {
                0x00ED_F2FA
            };
            let bot_col = if (row + col) % 2 == 0 {
                0x00C8_850E
            } else if focused {
                0x00B8_7A10
            } else {
                0x0094_A3B8
            };
            c.fill_gradient_v(cx, cy, cube, cube, top_col, bot_col);
            c.fill_rect_alpha(cx, cy, cube, 1, 0x00FF_FFFF, 80);
        }
    }
}

/// Draws a compact Topbar power symbol (`○` + vertical stem) used in power controls.
pub fn draw_power_icon(c: &mut Canvas, x: i32, y: i32, color: u32) {
    c.draw_line(x + 6, y + 1, x + 6, y + 6, color);
    c.draw_line(x + 2, y + 3, x + 2, y + 9, color);
    c.draw_line(x + 10, y + 3, x + 10, y + 9, color);
    c.draw_line(x + 3, y + 10, x + 9, y + 10, color);
    c.put_px(x + 3, y + 2, color);
    c.put_px(x + 9, y + 2, color);
}

/// Draws a compact Topbar battery icon (`~22x12`) with fill level `pct` (`0..=100`).
pub fn draw_battery_icon(c: &mut Canvas, x: i32, y: i32, pct: u8) {
    c.draw_rect(x, y + 1, 18, 10, MUTED);
    c.fill_rect(x + 18, y + 4, 2, 4, MUTED);
    let fill_w = ((i32::from(pct.min(100)) * 14) / 100).max(2);
    let col = if pct <= 20 {
        WARN_RED
    } else if pct <= 45 {
        ACCENT_YELLOW
    } else {
        OK_GREEN
    };
    c.fill_rect(x + 2, y + 3, fill_w, 6, col);
}

/// Draws Topbar Wi-Fi / Ethernet (`<..>`) status badge.
/// Draws the compact Topbar network badge (`30x14`): Wi-Fi label on boards with a radio,
/// otherwise an Ethernet `<..>` glyph built from centered primitives. `connected == false`
/// renders it greyed out (no link / no network stack yet).
pub fn draw_network_icon(c: &mut Canvas, x: i32, y: i32, has_wifi: bool, connected: bool) {
    // Connected = system accent colour (follows the colour scheme), like the Bluetooth badge.
    let col = if connected { ACCENT_YELLOW } else { MUTED };
    c.draw_box(
        x,
        y,
        30,
        14,
        PANEL_ALT,
        if connected { col } else { BORDER },
    );
    let cx = x + 15;
    let cy = y + 7;
    if has_wifi {
        let label = "WiFi";
        let w = crate::ubuntu::measure_ubuntu(label, 1);
        c.draw_text(cx - w / 2, y, label, col);
    } else {
        // `<` and `>` chevrons mirrored around the badge center, two 2x2 dots centered between.
        for d in 0..=3 {
            c.put_px(x + 5 + d, cy - d, col);
            c.put_px(x + 5 + d, cy + d, col);
            c.put_px(x + 24 - d, cy - d, col);
            c.put_px(x + 24 - d, cy + d, col);
        }
        c.fill_rect(cx - 4, cy - 1, 2, 2, col);
        c.fill_rect(cx + 2, cy - 1, 2, 2, col);
    }
    if !connected {
        // Diagonal strike: link down.
        c.draw_line(x + 3, y + 11, x + 26, y + 2, WARN_RED);
    }
}

/// Width of the Topbar Bluetooth badge drawn by [`draw_bluetooth_icon`].
pub const BLUETOOTH_ICON_W: i32 = 22;

/// Draws the Topbar Bluetooth badge in the same style as [`draw_network_icon`]: a 22x14 box with
/// the rune in the system accent colour when enabled, or greyed with a red strike when off.
pub fn draw_bluetooth_icon(c: &mut Canvas, x: i32, y: i32, enabled: bool) {
    let col = if enabled { ACCENT_YELLOW } else { MUTED };
    c.draw_box(
        x,
        y,
        BLUETOOTH_ICON_W,
        14,
        PANEL_ALT,
        if enabled { col } else { BORDER },
    );
    // Rune centred in the badge (7 px wide, 11 px tall).
    let bx = x + 7;
    let by = y + 1;
    c.draw_line(bx + 3, by + 1, bx + 3, by + 11, col);
    c.draw_line(bx + 3, by + 1, bx + 6, by + 4, col);
    c.draw_line(bx + 6, by + 4, bx, by + 9, col);
    c.draw_line(bx + 3, by + 11, bx + 6, by + 8, col);
    c.draw_line(bx + 6, by + 8, bx, by + 3, col);
    if !enabled {
        c.draw_line(x + 3, y + 11, x + BLUETOOTH_ICON_W - 4, y + 2, WARN_RED);
    }
}

//! Bilingual localization (`English` default + `Polski`) and `/user/config/os.cfg` persistence.

use crate::delta_abi::SysCaps;

/// Supported screen resolution presets shared across `drv-fb`, `compositor`, and `Settings`.
pub const DISPLAY_MODES: [(u16, u16); 5] =
    [(640, 480), (800, 480), (800, 600), (1024, 600), (1280, 720)];

/// Default Dock pin bitmask: Terminal (`0`), Notes (`2`), Files (`3`), Media (`4`), Settings (`7`).
/// Default Dock pins (Launcher `APPS` indices: Terminal, Notes, Files, Media, Settings).
pub const DEFAULT_PINNED_MASK: u32 = (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 6);
/// `os.cfg` `pins_v=` layout version; `2` = Launcher without the old "Sys Info" slot 1.
const PINS_LAYOUT_VERSION: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En = 0,
    Pl = 1,
}

#[derive(Clone, Copy)]
pub struct OsConfig {
    pub setup_done: bool,
    pub lang: Lang,
    pub clock_hh: u8,
    pub clock_mm: u8,
    pub date_day: u8,
    pub date_month: u8,
    pub date_year: u16,
    pub res_w: u16,
    pub res_h: u16,
    pub pinned_mask: u32,
    pub volume: u8,
    pub brightness: u8,
    pub audio_route: u8,
    pub high_score_brick: u32,
    pub high_score_tetris: u32,
    pub high_score_race: u32,
    /// Frosted-glass blur strength (`0` = off .. [`BLUR_MAX`]), set by the Settings slider.
    pub blur: u8,
    /// System colour scheme index (`theme::SCHEMES`, `0` = classic amber).
    pub accent: u8,
    /// Mouse cursor colour index (`theme::CURSOR_STYLES`, `0` = system accent).
    pub cursor: u8,
    /// Last automatic `/user` growth: [`GROW_NONE`], [`GROW_OK`] or [`GROW_FAILED`].
    pub grow_state: u8,
    /// `/user` partition size in MiB before / after the last growth.
    pub grow_from_mib: u32,
    pub grow_to_mib: u32,
}

/// `os.cfg` `grow_st=`: `/user` was never grown automatically.
pub const GROW_NONE: u8 = 0;
/// `/user` was grown to the end of the SD card.
pub const GROW_OK: u8 = 1;
/// The last growth attempt failed (the system kept the old size).
pub const GROW_FAILED: u8 = 2;

/// Maximum frosted blur strength (box-blur radius in pixels).
pub const BLUR_MAX: u8 = 8;
/// Default frosted blur strength.
pub const BLUR_DEFAULT: u8 = 4;

impl OsConfig {
    pub const fn defaults() -> Self {
        Self {
            setup_done: false,
            lang: Lang::En,
            clock_hh: 12,
            clock_mm: 0,
            date_day: 1,
            date_month: 12,
            date_year: 2026,
            res_w: 640,
            res_h: 480,
            pinned_mask: DEFAULT_PINNED_MASK,
            volume: 80,
            brightness: 100,
            audio_route: 0,
            high_score_brick: 0,
            high_score_tetris: 0,
            high_score_race: 0,
            blur: BLUR_DEFAULT,
            accent: 0,
            cursor: 0,
            grow_state: GROW_NONE,
            grow_from_mib: 0,
            grow_to_mib: 0,
        }
    }

    pub fn load_from_vfs(&mut self, vfs: usize) {
        let mut buf = [0u8; 384];
        let Ok(n) = libdelta::vfs_read_file(vfs, "/user/config/os.cfg", &mut buf) else {
            return;
        };
        let Ok(text) = core::str::from_utf8(&buf[..n]) else {
            return;
        };
        let mut pins_seen = false;
        let mut pins_ver = 1u32;
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "pins_v" => pins_ver = parse_u32(v.trim()),
                    "setup_done" => self.setup_done = v.trim() == "1",
                    "lang" => {
                        self.lang = if v.trim() == "pl" { Lang::Pl } else { Lang::En };
                    }
                    "hh" => self.clock_hh = parse_u32(v.trim()).min(23) as u8,
                    "mm" => self.clock_mm = parse_u32(v.trim()).min(59) as u8,
                    "dd" => self.date_day = parse_u32(v.trim()).clamp(1, 31) as u8,
                    "mo" => self.date_month = parse_u32(v.trim()).clamp(1, 12) as u8,
                    "yyyy" => self.date_year = parse_u32(v.trim()).clamp(2024, 2099) as u16,
                    "res_w" => self.res_w = parse_u32(v.trim()).clamp(640, 1280) as u16,
                    "res_h" => self.res_h = parse_u32(v.trim()).clamp(480, 720) as u16,
                    "pins" => {
                        self.pinned_mask = parse_u32(v.trim());
                        pins_seen = true;
                    }
                    "vol" => self.volume = parse_u32(v.trim()).min(100) as u8,
                    "bright" => self.brightness = parse_u32(v.trim()).clamp(20, 100) as u8,
                    "route" => self.audio_route = parse_u32(v.trim()).min(1) as u8,
                    "hs_brick" => self.high_score_brick = parse_u32(v.trim()),
                    "hs_tetris" => self.high_score_tetris = parse_u32(v.trim()),
                    "hs_race" => self.high_score_race = parse_u32(v.trim()),
                    "blur" => self.blur = parse_u32(v.trim()).min(u32::from(BLUR_MAX)) as u8,
                    "accent" => {
                        self.accent = parse_u32(v.trim())
                            .min(u32::from(crate::theme::SCHEME_COUNT - 1))
                            as u8;
                    }
                    "cursor" => {
                        self.cursor = parse_u32(v.trim())
                            .min(u32::from(crate::theme::CURSOR_STYLE_COUNT - 1))
                            as u8;
                    }
                    "grow_st" => self.grow_state = parse_u32(v.trim()).min(2) as u8,
                    "grow_from" => self.grow_from_mib = parse_u32(v.trim()),
                    "grow_to" => self.grow_to_mib = parse_u32(v.trim()),
                    _ => {}
                }
            }
        }
        if pins_seen && pins_ver < 2 {
            // v1 layout had "Sys Info" at index 1 (now in Settings > System Diagnostics):
            // drop that bit and shift the following apps down by one.
            let m = self.pinned_mask;
            self.pinned_mask = (m & 1) | ((m >> 1) & !1);
        }
        // Every process that loads the configuration draws with the chosen colour scheme.
        crate::theme::set_scheme(self.accent);
        if !DISPLAY_MODES.contains(&(self.res_w, self.res_h)) {
            self.res_w = 640;
            self.res_h = 480;
        }
    }

    pub fn save_to_vfs(&self, vfs: usize) {
        let _ = libdelta::vfs_mkdir(vfs, "/user/config");
        let mut buf = [0u8; 384];
        let mut fmt = BufWriter::new(&mut buf);
        fmt.str("setup_done=");
        fmt.str(if self.setup_done { "1\n" } else { "0\n" });
        fmt.str("lang=");
        fmt.str(if self.lang == Lang::Pl {
            "pl\n"
        } else {
            "en\n"
        });
        fmt.str("hh=");
        fmt.u32(u32::from(self.clock_hh));
        fmt.str("\nmm=");
        fmt.u32(u32::from(self.clock_mm));
        fmt.str("\ndd=");
        fmt.u32(u32::from(self.date_day));
        fmt.str("\nmo=");
        fmt.u32(u32::from(self.date_month));
        fmt.str("\nyyyy=");
        fmt.u32(u32::from(self.date_year));
        fmt.str("\nres_w=");
        fmt.u32(u32::from(self.res_w));
        fmt.str("\nres_h=");
        fmt.u32(u32::from(self.res_h));
        fmt.str("\npins_v=");
        fmt.u32(PINS_LAYOUT_VERSION);
        fmt.str("\npins=");
        fmt.u32(self.pinned_mask);
        fmt.str("\nvol=");
        fmt.u32(u32::from(self.volume));
        fmt.str("\nbright=");
        fmt.u32(u32::from(self.brightness));
        fmt.str("\nroute=");
        fmt.u32(u32::from(self.audio_route));
        fmt.str("\nhs_brick=");
        fmt.u32(self.high_score_brick);
        fmt.str("\nhs_tetris=");
        fmt.u32(self.high_score_tetris);
        fmt.str("\nhs_race=");
        fmt.u32(self.high_score_race);
        fmt.str("\nblur=");
        fmt.u32(u32::from(self.blur));
        fmt.str("\naccent=");
        fmt.u32(u32::from(self.accent));
        fmt.str("\ncursor=");
        fmt.u32(u32::from(self.cursor));
        if self.grow_state != GROW_NONE {
            fmt.str("\ngrow_st=");
            fmt.u32(u32::from(self.grow_state));
            fmt.str("\ngrow_from=");
            fmt.u32(self.grow_from_mib);
            fmt.str("\ngrow_to=");
            fmt.u32(self.grow_to_mib);
        }
        fmt.str("\n");
        let _ = libdelta::vfs_write_file(vfs, "/user/config/os.cfg", fmt.as_bytes());
    }
}

pub fn tr<'a>(lang: Lang, en: &'a str, pl: &'a str) -> &'a str {
    match lang {
        Lang::En => en,
        Lang::Pl => pl,
    }
}

pub fn wireless_enabled(caps: &SysCaps) -> bool {
    caps.has_wifi != 0 || caps.has_bluetooth != 0
}

pub struct BufWriter<'a> {
    buf: &'a mut [u8],
    pub pos: usize,
}

impl<'a> BufWriter<'a> {
    pub fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub fn str(&mut self, s: &str) {
        let n = s.len().min(self.buf.len().saturating_sub(self.pos));
        self.buf[self.pos..self.pos + n].copy_from_slice(&s.as_bytes()[..n]);
        self.pos += n;
    }

    pub fn u32(&mut self, mut val: u32) {
        if val == 0 {
            self.str("0");
            return;
        }
        let mut digits = [0u8; 10];
        let mut i = digits.len();
        while val > 0 && i > 0 {
            i -= 1;
            digits[i] = b'0' + (val % 10) as u8;
            val /= 10;
        }
        if let Ok(s) = core::str::from_utf8(&digits[i..]) {
            self.str(s);
        }
    }

    pub fn u32_pad2(&mut self, val: u32) {
        if val < 10 {
            self.str("0");
        }
        self.u32(val);
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.pos]).unwrap_or("")
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.pos]
    }
}

fn parse_u32(s: &str) -> u32 {
    let mut acc = 0u32;
    for b in s.as_bytes() {
        if b.is_ascii_digit() {
            acc = acc.saturating_mul(10).saturating_add(u32::from(b - b'0'));
        } else {
            break;
        }
    }
    acc
}

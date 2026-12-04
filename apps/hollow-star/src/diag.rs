//! Settings > System Diagnostics: every diagnostic view in one place, as tabs.
//!
//! - **Overview**: board, CPU, memory, SoC temperature, uptime, wireless, packages.
//! - **USB devices**: the `drv-kbd` enumeration log (`MSG_KBD_DIAG`) and bound keyboard/pointer.
//! - **Storage**: mounted filesystems with usage bars.
//! - **SD card**: whether `/user` was grown correctly, a map of the whole card and every MBR
//!   partition with its size (`MSG_VFS_SD_LAYOUT`).
//! - **Kernel**: `/proc/version`, `/proc/mounts`, `/proc/partitions`, Mach `.dkex` / `.dylib`.

use libdelta_ui::delta_abi::gpu::{
    GPU_TEST_NOT_RUN, GPU_TEST_OK, GpuInfoPacket, fault_stage_name, fault_test_name, renderer_name,
    test_status_name,
};
use libdelta_ui::delta_abi::power::{POWER_FLAG_CHARGING, PowerStatusPacket, gauge_name};
use libdelta_ui::delta_abi::sd::{
    SD_INFO_CSD_OK, SD_INFO_CSD_VERSION_SHIFT, SD_INFO_HIGH_CAPACITY,
};
use libdelta_ui::delta_abi::{
    IpcMessage, KBD_DIAG_KEYBOARD, KBD_DIAG_POINTER, KbdDiagPacket, MSG_KBD_ACK, MSG_KBD_DIAG,
    SVC_KBD, SdLayoutPacket, SdPartEntry, SysCaps, VfsPartitionStat, pack_msg, sd_role, unpack_msg,
};
use libdelta_ui::gfx::{
    ACCENT, ACCENT_AMBER, ACCENT_YELLOW, APP_W, BORDER, CYAN, Canvas, MUTED, OK_GREEN, PANEL, TEXT,
    WARN_RED,
};
use libdelta_ui::i18n::{GROW_FAILED, GROW_OK};
use libdelta_ui::{BufWriter, Lang, OsConfig, Rect, measure_ubuntu, tr, wireless_enabled};

use crate::{draw_button, panel};

pub const TAB_COUNT: u8 = 5;
/// Unpartitioned space at which `/user` is grown at boot (matches the compositor).
const GROW_MIN_FREE_SECTORS: u64 = 64 * 2048;
/// Map colours: `/system` (violet) and unpartitioned space; `/boot` = cyan, `/user` = accent.
const SYSTEM_COL: u32 = 0x009D_6BFF;
const FREE_COL: u32 = 0x0026_2E40;
const USB_LINES: usize = 24;
const PROC_MAX: usize = 640;

const TAB_Y: i32 = 58;
const TAB_W: i32 = 116;
const TAB_H: i32 = 24;
const CONTENT: Rect = Rect::new(16, 88, (APP_W - 32) as i32, 296);
pub const BTN_BACK: Rect = Rect::new(16, 392, 190, 28);
pub const BTN_REFRESH: Rect = Rect::new(214, 392, 150, 28);

fn tab_rect(i: u8) -> Rect {
    Rect::new(16 + i32::from(i) * (TAB_W + 6), TAB_Y, TAB_W, TAB_H)
}

fn tab_label(i: u8, lang: Lang) -> &'static str {
    match i {
        0 => tr(lang, "Overview", "Przeglad"),
        1 => tr(lang, "USB", "USB"),
        2 => tr(lang, "Storage", "Pamiec"),
        3 => tr(lang, "SD card", "Karta SD"),
        _ => tr(lang, "Kernel", "Jadro"),
    }
}

/// Values for the Overview tab gathered by `Apps.hsapp`.
pub struct Overview<'a> {
    pub caps: &'a SysCaps,
    pub temp_mc: u32,
    pub bundles: u32,
    pub dkex: u32,
    pub dylibs: u32,
}

pub struct Diagnostics {
    pub tab: u8,
    usb_lines: [[u8; 80]; USB_LINES],
    usb_lens: [u8; USB_LINES],
    usb_count: usize,
    usb_flags: u8,
    usb_ok: bool,
    proc_text: [u8; PROC_MAX],
    proc_len: usize,
    stats: [VfsPartitionStat; 4],
    stat_count: usize,
    card_sectors: u64,
    user_end: u64,
    layout: Option<SdLayoutPacket>,
    grow_state: u8,
    grow_from_mib: u32,
    grow_to_mib: u32,
    /// `svc.power` state (`None` = no `drv-power` or no fuel gauge).
    power: Option<PowerStatusPacket>,
    /// `svc.gpu` state (`None` = `drv-v3d` not running).
    gpu: Option<GpuInfoPacket>,
}

impl Diagnostics {
    pub fn new() -> Self {
        Self {
            tab: 0,
            usb_lines: [[0; 80]; USB_LINES],
            usb_lens: [0; USB_LINES],
            usb_count: 0,
            usb_flags: 0,
            usb_ok: false,
            proc_text: [0; PROC_MAX],
            proc_len: 0,
            // SAFETY: `VfsPartitionStat` is plain old data; all-zero is a valid empty value.
            stats: [unsafe { core::mem::zeroed() }; 4],
            stat_count: 0,
            card_sectors: 0,
            user_end: 0,
            layout: None,
            grow_state: 0,
            grow_from_mib: 0,
            grow_to_mib: 0,
            power: None,
            gpu: None,
        }
    }

    /// Re-reads every data source (USB log, filesystems, SD layout, `/proc`).
    pub fn refresh(&mut self, vfs: usize) {
        self.refresh_usb();
        self.stat_count = libdelta::vfs_statfs(vfs, &mut self.stats).unwrap_or(0);
        let (card, end) = libdelta::vfs_user_grow_info(vfs).unwrap_or((0, 0));
        self.card_sectors = card;
        self.user_end = end;
        self.layout = libdelta::vfs_sd_layout(vfs).ok();
        self.power = libdelta::service_lookup(libdelta_ui::delta_abi::SVC_POWER)
            .ok()
            .and_then(|cap| libdelta::power_status(cap).ok())
            .filter(|st| st.present != 0);
        self.gpu = libdelta::service_lookup(libdelta_ui::delta_abi::SVC_GPU)
            .ok()
            .and_then(|cap| libdelta::gpu_info(cap).ok());
        let mut cfg = OsConfig::defaults();
        cfg.load_from_vfs(vfs);
        self.grow_state = cfg.grow_state;
        self.grow_from_mib = cfg.grow_from_mib;
        self.grow_to_mib = cfg.grow_to_mib;

        self.proc_len = 0;
        for (title, path) in [
            ("# /proc/version", "/proc/version"),
            ("# /proc/mounts", "/proc/mounts"),
            ("# /proc/partitions", "/proc/partitions"),
        ] {
            self.append_proc(title.as_bytes());
            self.append_proc(b"\n");
            let mut buf = [0u8; 256];
            let n = libdelta::vfs_read_file(vfs, path, &mut buf).unwrap_or(0);
            self.append_proc(&buf[..n]);
            if n > 0 && buf[n - 1] != b'\n' {
                self.append_proc(b"\n");
            }
        }
    }

    fn append_proc(&mut self, bytes: &[u8]) {
        let n = bytes.len().min(PROC_MAX - self.proc_len);
        self.proc_text[self.proc_len..self.proc_len + n].copy_from_slice(&bytes[..n]);
        self.proc_len += n;
    }

    fn refresh_usb(&mut self) {
        self.usb_count = 0;
        self.usb_ok = false;
        let Ok(kbd) = libdelta::service_lookup(SVC_KBD) else {
            return;
        };
        let Some(head) = query_usb_diag(kbd, 0) else {
            return;
        };
        self.usb_ok = true;
        self.usb_flags = head.flags;
        let count = usize::from(head.count).min(USB_LINES);
        for i in 0..count {
            let pkt = if i == 0 {
                head
            } else {
                match query_usb_diag(kbd, i as u8) {
                    Some(p) => p,
                    None => break,
                }
            };
            let n = usize::from(pkt.len).min(80);
            self.usb_lines[i] = [0; 80];
            self.usb_lines[i][..n].copy_from_slice(&pkt.text[..n]);
            self.usb_lens[i] = n as u8;
            self.usb_count = i + 1;
        }
    }

    pub fn next_tab(&mut self, delta: i32) {
        let n = i32::from(TAB_COUNT);
        self.tab = (i32::from(self.tab) + delta).rem_euclid(n) as u8;
    }

    /// Tab under app-local `(x, y)`, if any.
    pub fn tab_at(x: i32, y: i32) -> Option<u8> {
        (0..TAB_COUNT).find(|&i| tab_rect(i).contains(x, y))
    }

    pub fn render(&self, c: &mut Canvas, lang: Lang, ov: &Overview<'_>) {
        crate::draw_app_header(
            c,
            tr(lang, "System Diagnostics", "Diagnostyka systemu"),
            tr(
                lang,
                "[Tab] Next  [R] Refresh  [Esc] Settings",
                "[Tab] Dalej  [R] Odswiez  [Esc] Ustawienia",
            ),
        );
        for i in 0..TAB_COUNT {
            draw_button(c, tab_rect(i), tab_label(i, lang), i == self.tab);
        }
        panel(c, CONTENT.x, CONTENT.y, CONTENT.w, CONTENT.h, PANEL, BORDER);
        match self.tab {
            0 => {
                render_overview(c, lang, ov);
                self.render_power(c, lang, CONTENT.y + 14 + 26 * 7);
                self.render_gpu(c, lang, CONTENT.y + 14 + 26 * 8);
            }
            1 => self.render_usb(c, lang),
            2 => self.render_storage(c, lang),
            3 => self.render_sd_card(c, lang),
            _ => self.render_kernel(c, lang),
        }
        draw_button(
            c,
            BTN_BACK,
            tr(lang, "< Settings [Esc]", "< Ustawienia [Esc]"),
            false,
        );
        draw_button(
            c,
            BTN_REFRESH,
            tr(lang, "Refresh [R]", "Odswiez [R]"),
            false,
        );
    }

    fn render_usb(&self, c: &mut Canvas, lang: Lang) {
        let x = CONTENT.x + 16;
        let mut y = CONTENT.y + 12;
        if !self.usb_ok {
            c.draw_text(
                x,
                y,
                tr(
                    lang,
                    "USB driver not available.",
                    "Sterownik USB niedostepny.",
                ),
                WARN_RED,
            );
            return;
        }
        let ok = |b: bool| if b { "OK" } else { "-" };
        let mut s = [0u8; 80];
        let mut w = BufWriter::new(&mut s);
        w.str(tr(lang, "Keyboard: ", "Klawiatura: "));
        w.str(ok(self.usb_flags & KBD_DIAG_KEYBOARD != 0));
        w.str(tr(lang, "    Mouse / pointer: ", "    Mysz / wskaznik: "));
        w.str(ok(self.usb_flags & KBD_DIAG_POINTER != 0));
        let all = self.usb_flags & (KBD_DIAG_KEYBOARD | KBD_DIAG_POINTER)
            == (KBD_DIAG_KEYBOARD | KBD_DIAG_POINTER);
        c.draw_text(x, y, w.as_str(), if all { OK_GREEN } else { ACCENT_AMBER });
        y += 22;
        let max_rows = ((CONTENT.y + CONTENT.h - 10 - y) / 15) as usize;
        let skip = self.usb_count.saturating_sub(max_rows);
        for i in skip..self.usb_count {
            let line = core::str::from_utf8(&self.usb_lines[i][..usize::from(self.usb_lens[i])])
                .unwrap_or("?");
            c.draw_mono_text(x, y, line, TEXT);
            y += 15;
        }
    }

    fn render_storage(&self, c: &mut Canvas, lang: Lang) {
        let x = CONTENT.x + 16;
        let mut y = CONTENT.y + 12;
        let bar_x = x + 250;
        let bar_w = CONTENT.w - 290;
        for st in &self.stats[..self.stat_count] {
            let m = core::str::from_utf8(&st.mount[..usize::from(st.mount_len)]).unwrap_or("?");
            let f = core::str::from_utf8(&st.fs_type[..usize::from(st.fs_len)]).unwrap_or("?");
            let used = st.total_bytes.saturating_sub(st.free_bytes);
            let mut s = [0u8; 80];
            let mut w = BufWriter::new(&mut s);
            w.str(m);
            w.str("  (");
            w.str(f);
            w.str(")");
            c.draw_text(x, y, w.as_str(), TEXT);
            let mut u = [0u8; 48];
            let mut uw = BufWriter::new(&mut u);
            uw.u32((used / (1024 * 1024)) as u32);
            uw.str(" / ");
            uw.u32((st.total_bytes / (1024 * 1024)).max(1) as u32);
            uw.str(" MiB");
            c.draw_text(x + 120, y, uw.as_str(), MUTED);
            c.fill_rect(bar_x, y + 4, bar_w, 8, BORDER);
            let fill = if st.total_bytes > 0 {
                (i64::from(bar_w) * used as i64 / st.total_bytes as i64) as i32
            } else {
                0
            };
            if fill > 0 {
                c.fill_gradient_h(bar_x, y + 4, fill.max(2), 8, ACCENT_YELLOW, ACCENT_AMBER);
            }
            y += 30;
        }
        y += 8;
        c.draw_text(
            x,
            y,
            tr(
                lang,
                "SD card layout and /user growth: see the \"SD card\" tab [4].",
                "Uklad karty SD i rozszerzanie /user: zakladka \"Karta SD\" [4].",
            ),
            MUTED,
        );
    }

    /// Overview line: GPU (VideoCore IV V3D) and the renderer composing frames.
    fn render_gpu(&self, c: &mut Canvas, lang: Lang, y: i32) {
        let x = CONTENT.x + 18;
        let info = self.gpu.unwrap_or_default();
        let mut s = [0u8; 112];
        let mut w = BufWriter::new(&mut s);
        if info.present != 0 {
            w.str("GPU: VideoCore IV V3D ");
            w.u32(u32::from(info.slices));
            w.str("x");
            w.u32(u32::from(info.qpus_per_slice));
            w.str(" QPU");
            if info.clock_mhz > 0 {
                w.str(" @ ");
                w.u32(u32::from(info.clock_mhz));
                w.str(" MHz");
            }
            w.str(tr(lang, " | Renderer: ", " | Renderer: "));
        } else {
            w.str(tr(
                lang,
                "GPU: V3D not available | Renderer: ",
                "GPU: V3D niedostepny | Renderer: ",
            ));
        }
        w.str(renderer_name(info.renderer));
        c.draw_text(
            x,
            y,
            w.as_str(),
            if info.present != 0 { CYAN } else { MUTED },
        );
        if info.present == 0 {
            return;
        }

        // TBA-2.2 self-test: hardware fill (render-only control list) and bin -> render.
        let mut s = [0u8; 112];
        let mut w = BufWriter::new(&mut s);
        w.str(tr(lang, "GPU fill: ", "Wypelnianie GPU: "));
        w.str(test_status_name(info.fill_status));
        if info.fill_us != 0 {
            w.str(" (");
            w.u32(info.fill_us);
            w.str(" us, CPU ");
            w.u32(info.cpu_fill_us);
            w.str(" us)");
        }
        w.str(" | bin+render: ");
        w.str(test_status_name(info.pipeline_status));
        let ok = info.fill_status == GPU_TEST_OK && info.pipeline_status == GPU_TEST_OK;
        let color = if ok {
            CYAN
        } else if info.fill_status == GPU_TEST_NOT_RUN {
            MUTED
        } else {
            ACCENT
        };
        c.draw_text(x, y + 26, w.as_str(), color);

        // TBA-2.3 QPU fragment shaders: textured quad, opaque and premultiplied-alpha blend.
        let mut s = [0u8; 112];
        let mut w = BufWriter::new(&mut s);
        w.str(tr(lang, "QPU blit: ", "QPU blit: "));
        w.str(test_status_name(info.blit_status));
        if info.fault_test == 0 {
            w.str(tr(lang, " | alpha blend: ", " | mieszanie alfa: "));
            w.str(test_status_name(info.blend_status));
        } else {
            // Where the first job failed, with raw registers for bug reports.
            w.str(" ");
            w.str(fault_test_name(info.fault_test));
            w.str("/");
            w.str(fault_stage_name(info.fault_stage));
            for v in info.fault {
                w.str(" ");
                for byte in v.to_be_bytes() {
                    w.str(hex2(byte).as_str());
                }
            }
        }
        let ok = info.blit_status == GPU_TEST_OK
            && info.blend_status == GPU_TEST_OK
            && info.fault_test == 0;
        let color = if ok {
            CYAN
        } else if info.blit_status == GPU_TEST_NOT_RUN {
            MUTED
        } else {
            ACCENT
        };
        c.draw_text(x, y + 52, w.as_str(), color);
    }

    /// Overview line: detected UPS / battery fuel gauge.
    fn render_power(&self, c: &mut Canvas, lang: Lang, y: i32) {
        let x = CONTENT.x + 18;
        let Some(p) = self.power else {
            c.draw_text(
                x,
                y,
                tr(
                    lang,
                    "Power: no UPS / battery fuel gauge (battery icon hidden)",
                    "Zasilanie: brak UPS / czujnika baterii (ikona ukryta)",
                ),
                MUTED,
            );
            return;
        };
        let mut s = [0u8; 96];
        let mut w = BufWriter::new(&mut s);
        w.str(tr(lang, "Power: UPS ", "Zasilanie: UPS "));
        w.str(gauge_name(p.gauge));
        w.str(" @0x");
        w.str(hex2(p.i2c_addr).as_str());
        w.str("  ");
        w.u32(u32::from(p.percent));
        w.str("%");
        if p.millivolts > 0 {
            w.str("  ");
            w.u32(u32::from(p.millivolts / 1000));
            w.str(".");
            w.u32_pad2(u32::from(p.millivolts % 1000 / 10));
            w.str(" V");
        }
        if p.flags & POWER_FLAG_CHARGING != 0 {
            w.str(tr(lang, "  charging", "  ladowanie"));
        }
        c.draw_text(x, y, w.as_str(), OK_GREEN);
    }

    /// `/statfs` entry for `mount`, if mounted.
    fn stat_for(&self, mount: &str) -> Option<&VfsPartitionStat> {
        self.stats[..self.stat_count]
            .iter()
            .find(|st| &st.mount[..usize::from(st.mount_len)] == mount.as_bytes())
    }

    fn render_sd_card(&self, c: &mut Canvas, lang: Lang) {
        let x = CONTENT.x + 16;
        let w = CONTENT.w - 32;
        let mut y = CONTENT.y + 12;
        let mib = |sectors: u64| (sectors / 2048) as u32;

        let Some(layout) = self.layout.filter(|l| l.card_sectors > 0) else {
            c.draw_text(
                x,
                y,
                tr(
                    lang,
                    "SD card size unknown (CSD not read) - /user cannot be grown.",
                    "Nieznany rozmiar karty SD (brak CSD) - /user nie da sie rozszerzyc.",
                ),
                WARN_RED,
            );
            return;
        };
        let card = layout.card_sectors;
        let user = layout.parts.iter().find(|p| p.role == sd_role::USER);

        // 1. Verdict: did /user grow correctly?
        let (verdict, col) = self.growth_verdict(lang, card, user);
        c.draw_text(x, y, verdict.as_str(), col);
        y += 20;

        // 2. Last automatic growth (os.cfg record).
        let mut s = [0u8; 120];
        let mut bw = BufWriter::new(&mut s);
        match self.grow_state {
            GROW_OK => {
                bw.str(tr(
                    lang,
                    "Last growth: /user ",
                    "Ostatnie rozszerzenie: /user ",
                ));
                bw.u32(self.grow_from_mib);
                bw.str(" -> ");
                bw.u32(self.grow_to_mib);
                bw.str(tr(lang, " MiB (OK)", " MiB (OK)"));
            }
            GROW_FAILED => {
                bw.str(tr(
                    lang,
                    "Last growth attempt FAILED (/user kept ",
                    "Ostatnia proba rozszerzenia NIEUDANA (/user ma ",
                ));
                bw.u32(self.grow_to_mib);
                bw.str(" MiB)");
            }
            _ => bw.str(tr(
                lang,
                "No automatic growth recorded yet.",
                "Brak zapisu automatycznego rozszerzenia.",
            )),
        }
        let rec_col = match self.grow_state {
            GROW_OK => OK_GREEN,
            GROW_FAILED => WARN_RED,
            _ => MUTED,
        };
        c.draw_text(x, y, bw.as_str(), rec_col);
        y += 20;

        // 3. Card summary.
        let mut s = [0u8; 120];
        let mut bw = BufWriter::new(&mut s);
        bw.str(tr(lang, "Card: ", "Karta: "));
        bw.u32(mib(card));
        bw.str(" MiB  (");
        let flags = u64::from(layout.card_flags);
        bw.str(if flags & SD_INFO_HIGH_CAPACITY != 0 {
            "SDHC/SDXC"
        } else {
            "SDSC"
        });
        if flags & SD_INFO_CSD_OK != 0 {
            bw.str(", CSD v");
            bw.u32(((flags >> SD_INFO_CSD_VERSION_SHIFT) & 0xFF) as u32 + 1);
        }
        bw.str(")");
        c.draw_text(x, y, bw.as_str(), TEXT);
        y += 24;

        // 4. Map of the whole card.
        draw_card_map(c, x, y, w, 26, card, &layout.parts);
        y += 30;
        c.draw_text(x, y, "0", MUTED);
        let mut s = [0u8; 32];
        let mut bw = BufWriter::new(&mut s);
        bw.u32(mib(card));
        bw.str(" MiB");
        c.draw_text_right(x + w, y, bw.as_str(), MUTED);
        y += 22;

        // 5. Partition table.
        let cols = [x, x + 128, x + 236, x + 330, x + 430];
        let head = [
            tr(lang, "Partition", "Partycja"),
            tr(lang, "Type", "Typ"),
            tr(lang, "Start", "Poczatek"),
            tr(lang, "Size", "Rozmiar"),
            tr(lang, "Used / FS (MiB)", "Uzyte / FS (MiB)"),
        ];
        for (cx, h) in cols.iter().zip(head) {
            c.draw_text(*cx, y, h, ACCENT);
        }
        y += 18;
        c.fill_rect(x, y - 3, w, 1, BORDER);
        let mut last_end = 0u64;
        for (i, p) in layout.parts.iter().enumerate() {
            if p.sectors == 0 {
                continue;
            }
            last_end = last_end.max(u64::from(p.start_lba) + u64::from(p.sectors));
            c.fill_rect(x, y + 3, 10, 10, part_color(p.role));
            let mut s = [0u8; 32];
            let mut bw = BufWriter::new(&mut s);
            bw.str("p");
            bw.u32(i as u32 + 1);
            bw.str(" ");
            bw.str(role_mount(p.role));
            c.draw_text(cols[0] + 16, y, bw.as_str(), TEXT);
            let mut s = [0u8; 32];
            let mut bw = BufWriter::new(&mut s);
            bw.str(type_name(p.part_type));
            bw.str(" 0x");
            bw.str(hex2(p.part_type).as_str());
            c.draw_text(cols[1], y, bw.as_str(), MUTED);
            let mut s = [0u8; 24];
            let mut bw = BufWriter::new(&mut s);
            bw.u32(p.start_lba / 2048);
            bw.str(" MiB");
            c.draw_text(cols[2], y, bw.as_str(), MUTED);
            let mut s = [0u8; 24];
            let mut bw = BufWriter::new(&mut s);
            bw.u32(p.sectors / 2048);
            bw.str(" MiB");
            c.draw_text(cols[3], y, bw.as_str(), TEXT);
            if let Some(st) = self.stat_for(role_mount(p.role)) {
                let used = st.total_bytes.saturating_sub(st.free_bytes);
                let mut s = [0u8; 32];
                let mut bw = BufWriter::new(&mut s);
                bw.u32((used / (1024 * 1024)) as u32);
                bw.str(" / ");
                bw.u32((st.total_bytes / (1024 * 1024)) as u32);
                c.draw_text(cols[4], y, bw.as_str(), MUTED);
            }
            y += 18;
        }
        let free = card.saturating_sub(last_end);
        c.fill_rect(x, y + 3, 10, 10, FREE_COL);
        c.draw_rect(x, y + 3, 10, 10, MUTED);
        c.draw_text(
            cols[0] + 16,
            y,
            tr(lang, "Unpartitioned", "Nieprzydzielone"),
            TEXT,
        );
        let mut s = [0u8; 24];
        let mut bw = BufWriter::new(&mut s);
        bw.u32(mib(last_end));
        bw.str(" MiB");
        c.draw_text(cols[2], y, bw.as_str(), MUTED);
        let mut s = [0u8; 24];
        let mut bw = BufWriter::new(&mut s);
        bw.u32(mib(free));
        bw.str(" MiB");
        c.draw_text(
            cols[3],
            y,
            bw.as_str(),
            if free >= GROW_MIN_FREE_SECTORS {
                ACCENT_AMBER
            } else {
                TEXT
            },
        );
    }

    /// One-line answer to "did /user grow to the whole card?" and its colour.
    fn growth_verdict(
        &self,
        lang: Lang,
        card: u64,
        user: Option<&SdPartEntry>,
    ) -> (VerdictLine, u32) {
        let mut v = VerdictLine::new();
        let Some(user) = user else {
            v.push(tr(
                lang,
                "No /user partition found.",
                "Nie znaleziono partycji /user.",
            ));
            return (v, WARN_RED);
        };
        let end = u64::from(user.start_lba) + u64::from(user.sectors);
        let free = card.saturating_sub(end);
        let part_mib = user.sectors / 2048;
        let fs_mib = self
            .stat_for("/user")
            .map_or(0, |st| (st.total_bytes / (1024 * 1024)) as u32);
        if free >= GROW_MIN_FREE_SECTORS {
            v.push(tr(lang, "/user NOT grown: ", "/user NIE rozszerzony: "));
            v.num((free / 2048) as u32);
            v.push(tr(
                lang,
                " MiB free - grows on next boot",
                " MiB wolne - nastapi przy starcie",
            ));
            return (
                v,
                if self.grow_state == GROW_FAILED {
                    WARN_RED
                } else {
                    ACCENT_AMBER
                },
            );
        }
        // The filesystem must fill its partition too (allow DeltaFS block rounding).
        if fs_mib + 1 < part_mib {
            v.push(tr(
                lang,
                "Partition grown, but DeltaFS has only ",
                "Partycja powiekszona, ale DeltaFS ma tylko ",
            ));
            v.num(fs_mib);
            v.push(" / ");
            v.num(part_mib);
            v.push(" MiB");
            return (v, WARN_RED);
        }
        v.push(tr(
            lang,
            "OK: /user uses the whole SD card (",
            "OK: /user zajmuje cala karte SD (",
        ));
        v.num(part_mib);
        v.push(" MiB)");
        (v, OK_GREEN)
    }

    fn render_kernel(&self, c: &mut Canvas, _lang: Lang) {
        let x = CONTENT.x + 16;
        let mut y = CONTENT.y + 12;
        let text = core::str::from_utf8(&self.proc_text[..self.proc_len]).unwrap_or("");
        let max_chars = ((CONTENT.w - 32) / 8) as usize;
        for line in text.lines() {
            if y > CONTENT.y + CONTENT.h - 34 {
                break;
            }
            let mut end = line.len().min(max_chars);
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            let col = if line.starts_with('#') { ACCENT } else { TEXT };
            c.draw_mono_text(x, y, &line[..end], col);
            y += 15;
        }
        c.draw_text(
            x,
            CONTENT.y + CONTENT.h - 24,
            "Mach/OSX: /system/Library/Extensions (*.dkex) + /system/lib/*.dylib",
            CYAN,
        );
    }
}

fn render_overview(c: &mut Canvas, lang: Lang, ov: &Overview<'_>) {
    let x = CONTENT.x + 18;
    let mut y = CONTENT.y + 14;
    c.draw_text(x, y, ov.caps.board_name_str(), ACCENT);
    y += 26;
    c.draw_text(
        x,
        y,
        tr(
            lang,
            "Architecture: ARM64 (4x Cortex-A53 SMP) | EL0 Microkernel",
            "Architektura: ARM64 (4x Cortex-A53 SMP) | Mikrojadro EL0",
        ),
        TEXT,
    );
    y += 26;
    let mut ram = [0u8; 64];
    let mut rw = BufWriter::new(&mut ram);
    rw.str(tr(lang, "Memory: ", "Pamiec: "));
    rw.u32((ov.caps.ram_free_bytes / (1024 * 1024)) as u32);
    rw.str(" MiB free / ");
    rw.u32((ov.caps.ram_total_bytes / (1024 * 1024)) as u32);
    rw.str(" MiB total");
    c.draw_text(x, y, rw.as_str(), OK_GREEN);
    y += 26;
    let mut th = [0u8; 64];
    let mut tw = BufWriter::new(&mut th);
    tw.str(tr(lang, "SoC Temp: ", "Temp SoC: "));
    tw.u32(ov.temp_mc / 1000);
    tw.str(" C | Uptime: ");
    tw.u32((ov.caps.uptime_ms / 1000) as u32);
    tw.str(" s");
    c.draw_text(x, y, tw.as_str(), CYAN);
    y += 26;
    c.draw_text(
        x,
        y,
        if wireless_enabled(ov.caps) {
            tr(
                lang,
                "Wireless: Wi-Fi / BT available",
                "Lacznosc: Wi-Fi / BT dostepne",
            )
        } else {
            tr(
                lang,
                "Wireless: None (Raspberry Pi Ethernet)",
                "Lacznosc: brak modulu Wi-Fi/BT",
            )
        },
        MUTED,
    );
    y += 26;
    let mut pkg = [0u8; 80];
    let mut pw = BufWriter::new(&mut pkg);
    pw.str(tr(lang, "Packages & Ext: ", "Pakiety i rozszerzenia: "));
    pw.u32(ov.bundles);
    pw.str(" .hsapp  |  ");
    pw.u32(ov.dkex);
    pw.str(" .dkex  |  ");
    pw.u32(ov.dylibs);
    pw.str(" .dylib");
    c.draw_text(x, y, pw.as_str(), ACCENT_AMBER);
    y += 26;
    let mut v = [0u8; 64];
    let mut vw = BufWriter::new(&mut v);
    vw.str("Hollow Star OS Deck v");
    vw.str(env!("CARGO_PKG_VERSION"));
    c.draw_text(x, y, vw.as_str(), MUTED);
}

fn query_usb_diag(kbd: usize, line: u8) -> Option<KbdDiagPacket> {
    let mut req_pkt = KbdDiagPacket::empty();
    req_pkt.line = line;
    let req = pack_msg(MSG_KBD_DIAG, &req_pkt);
    let mut reply = IpcMessage::new(0);
    libdelta::port_call(kbd, &req, &mut reply).ok()?;
    if reply.tag != MSG_KBD_ACK || reply.flags != 0 {
        return None;
    }
    unpack_msg::<KbdDiagPacket>(&reply)
}

/// Small owned text line (the verdict outlives its `BufWriter`).
struct VerdictLine {
    buf: [u8; 112],
    len: usize,
}

impl VerdictLine {
    fn new() -> Self {
        Self {
            buf: [0; 112],
            len: 0,
        }
    }

    fn push(&mut self, s: &str) {
        let n = s.len().min(self.buf.len() - self.len);
        self.buf[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
    }

    fn num(&mut self, v: u32) {
        let mut tmp = [0u8; 12];
        let mut w = BufWriter::new(&mut tmp);
        w.u32(v);
        let n = w.as_bytes().len();
        let mut digits = [0u8; 12];
        digits[..n].copy_from_slice(w.as_bytes());
        self.push(core::str::from_utf8(&digits[..n]).unwrap_or("?"));
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

fn hex2(v: u8) -> VerdictLine {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut l = VerdictLine::new();
    let b = [HEX[usize::from(v >> 4)], HEX[usize::from(v & 0xF)]];
    l.push(core::str::from_utf8(&b).unwrap_or("??"));
    l
}

fn role_mount(role: u8) -> &'static str {
    match role {
        sd_role::BOOT => "/boot",
        sd_role::SYSTEM => "/system",
        sd_role::USER => "/user",
        sd_role::EXT2 => "/ext2",
        _ => "-",
    }
}

fn part_color(role: u8) -> u32 {
    match role {
        sd_role::BOOT => CYAN,
        sd_role::SYSTEM => SYSTEM_COL,
        sd_role::USER => ACCENT_YELLOW,
        _ => MUTED,
    }
}

fn type_name(t: u8) -> &'static str {
    match t {
        0x0B | 0x0C => "FAT32",
        0xDF => "DeltaFS",
        0x83 => "Linux",
        _ => "?",
    }
}

/// Proportional bar of the whole card: one segment per partition (at least 4 px wide so tiny
/// partitions stay visible), unpartitioned space in the background colour.
fn draw_card_map(
    c: &mut Canvas,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    card: u64,
    parts: &[SdPartEntry; 4],
) {
    c.fill_rect(x, y, w, h, FREE_COL);
    let to_x = |lba: u64| x + (i64::from(w) * lba.min(card) as i64 / card.max(1) as i64) as i32;
    let mut min_x = x;
    for p in parts.iter().filter(|p| p.sectors > 0) {
        let start = u64::from(p.start_lba);
        let x0 = to_x(start).max(min_x);
        let x1 = to_x(start + u64::from(p.sectors)).max(x0 + 4).min(x + w);
        let col = part_color(p.role);
        c.fill_rect(x0, y, x1 - x0, h, col);
        c.fill_rect(x1 - 1, y, 1, h, PANEL);
        let label = role_mount(p.role);
        if x1 - x0 > measure_ubuntu(label, 1) + 10 {
            c.draw_text(x0 + 6, y + (h - 14) / 2, label, PANEL);
        }
        min_x = x1;
    }
    c.draw_rect(x, y, w, h, BORDER);
}

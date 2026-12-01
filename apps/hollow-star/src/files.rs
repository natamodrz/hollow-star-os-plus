//! Windows-style File Explorer for `Apps.hsapp`: Back / Forward / Up toolbar with a breadcrumb
//! address bar, command bar, navigation pane (Favorites / Computer), details view
//! (Name / Type / Size) with icons, preview pane and status bar.
//!
//! Directory listings come from `MSG_VFS_READDIR` text lines (`[DIR]  name/`,
//! `[FILE] name (123 B)`, `[DEV]  name`, `[PROC] name`) and are parsed into [`Entry`] records,
//! sorted folders-first, and cached until the folder changes.

use libdelta_ui::gfx::{
    ACCENT, ACCENT_YELLOW, BORDER, CYAN, Canvas, MUTED, PANEL, PANEL_ALT, TEXT,
};
use libdelta_ui::{BufWriter, Lang, Rect, measure_ubuntu, tr};

use crate::{draw_button, panel};

const PATH_MAX: usize = 128;
const NAME_MAX: usize = 64;
const MAX_ENTRIES: usize = 64;
const HISTORY: usize = 8;
const PREVIEW_MAX: usize = 512;
/// Two clicks on the same row within this many milliseconds open it.
const DOUBLE_CLICK_MS: u64 = 450;

// ---- Layout (app-local coordinates inside the 640 x 446 app area) ----
pub const BTN_BACK: Rect = Rect::new(10, 8, 30, 26);
pub const BTN_FWD: Rect = Rect::new(44, 8, 30, 26);
pub const BTN_UP: Rect = Rect::new(78, 8, 30, 26);
const ADDRESS: Rect = Rect::new(114, 8, 516, 26);
pub const BTN_OPEN: Rect = Rect::new(10, 40, 84, 22);
pub const BTN_COPY: Rect = Rect::new(98, 40, 118, 22);
pub const BTN_REFRESH: Rect = Rect::new(220, 40, 96, 22);
const NAV: Rect = Rect::new(8, 68, 140, 350);
const LIST: Rect = Rect::new(152, 68, 318, 350);
const PREVIEW: Rect = Rect::new(474, 68, 158, 350);
const STATUS_Y: i32 = 424;
const HEADER_H: i32 = 22;
const ROW_H: i32 = 20;
const COL_TYPE_X: i32 = LIST.x + 178;
const COL_SIZE_R: i32 = LIST.x + LIST.w - 8;

/// Navigation pane entries: `(label EN, label PL, path)`; `None` path = section header.
const NAV_ITEMS: [(&str, &str, Option<&str>); 11] = [
    ("Favorites", "Ulubione", None),
    ("Home", "Folder domowy", Some("/user")),
    ("Notes", "Notatki", Some("/user/notes")),
    ("Apps", "Aplikacje", Some("/system/apps")),
    ("Computer", "Komputer", None),
    ("This device", "Ten komputer", Some("/")),
    ("Boot (FAT32)", "Boot (FAT32)", Some("/boot")),
    ("System", "System", Some("/system")),
    ("User", "Uzytkownik", Some("/user")),
    ("Devices", "Urzadzenia", Some("/dev")),
    ("Kernel (proc)", "Jadro (proc)", Some("/proc")),
];
const NAV_ROW_H: i32 = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    App,
    File,
    Device,
    Proc,
}

#[derive(Clone, Copy)]
pub struct Entry {
    name: [u8; NAME_MAX],
    name_len: u8,
    pub kind: Kind,
    pub size: u32,
}

impl Entry {
    const EMPTY: Self = Self {
        name: [0; NAME_MAX],
        name_len: 0,
        kind: Kind::File,
        size: 0,
    };

    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.name_len)]).unwrap_or("?")
    }

    fn sort_key(&self) -> (u8, &[u8]) {
        let group = match self.kind {
            Kind::Folder | Kind::App => 0,
            _ => 1,
        };
        (group, &self.name[..usize::from(self.name_len)])
    }
}

/// What the caller must do after an explorer action.
pub enum Action {
    None,
    Redraw,
    /// Launch the `.hsapp` bundle executable at this path.
    Launch([u8; PATH_MAX], usize),
    /// Open this text file in Notes.
    OpenNote([u8; PATH_MAX], usize),
}

#[derive(Clone, Copy)]
struct PathBuf {
    buf: [u8; PATH_MAX],
    len: usize,
}

impl PathBuf {
    const ROOT: Self = {
        let mut buf = [0u8; PATH_MAX];
        buf[0] = b'/';
        Self { buf, len: 1 }
    };

    fn from_str(s: &str) -> Self {
        let mut p = Self {
            buf: [0; PATH_MAX],
            len: 0,
        };
        let n = s.len().min(PATH_MAX);
        p.buf[..n].copy_from_slice(&s.as_bytes()[..n]);
        p.len = n.max(1);
        if n == 0 {
            p.buf[0] = b'/';
        }
        p
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("/")
    }

    /// `self + "/" + name` (if it fits).
    fn join(&self, name: &str) -> Option<Self> {
        let mut p = *self;
        if p.len == 0 || p.buf[p.len - 1] != b'/' {
            if p.len >= PATH_MAX {
                return None;
            }
            p.buf[p.len] = b'/';
            p.len += 1;
        }
        let n = name.len();
        if p.len + n > PATH_MAX {
            return None;
        }
        p.buf[p.len..p.len + n].copy_from_slice(name.as_bytes());
        p.len += n;
        Some(p)
    }

    fn parent(&self) -> Self {
        let s = self.as_str().trim_end_matches('/');
        match s.rfind('/') {
            Some(0) | None => Self::ROOT,
            Some(i) => Self::from_str(&s[..i]),
        }
    }
}

pub struct Explorer {
    path: PathBuf,
    entries: [Entry; MAX_ENTRIES],
    count: usize,
    /// Listing was cut short (more than [`MAX_ENTRIES`] entries).
    truncated: bool,
    pub sel: usize,
    scroll: usize,
    back: [PathBuf; HISTORY],
    back_len: usize,
    fwd: [PathBuf; HISTORY],
    fwd_len: usize,
    preview: [u8; PREVIEW_MAX],
    preview_len: usize,
    /// The folder could not be opened (shown in the list area).
    error: bool,
    last_click_ms: u64,
    last_click_idx: usize,
}

/// Parses one `MSG_VFS_READDIR` line.
fn parse_line(line: &str) -> Option<Entry> {
    let line = line.trim_end();
    let (kind, rest) = if let Some(r) = line.strip_prefix("[DIR]") {
        (Kind::Folder, r)
    } else if let Some(r) = line.strip_prefix("[FILE]") {
        (Kind::File, r)
    } else if let Some(r) = line.strip_prefix("[DEV]") {
        (Kind::Device, r)
    } else {
        (Kind::Proc, line.strip_prefix("[PROC]")?)
    };
    let mut name = rest.trim_start();
    let mut size = 0u32;
    let mut kind = kind;
    match kind {
        Kind::Folder => {
            name = name.trim_end_matches('/');
            if name.ends_with(".hsapp") {
                kind = Kind::App;
            }
        }
        Kind::File => {
            // "name (123 B)"
            if let Some(open) = name.rfind(" (")
                && name.ends_with(" B)")
            {
                let num = &name[open + 2..name.len() - 3];
                size = num.parse().unwrap_or(0);
                name = &name[..open];
            }
        }
        _ => {}
    }
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    let mut e = Entry::EMPTY;
    let n = name.len().min(NAME_MAX);
    e.name[..n].copy_from_slice(&name.as_bytes()[..n]);
    e.name_len = n as u8;
    e.kind = kind;
    e.size = size;
    Some(e)
}

/// Human-readable size ("512 B", "1.5 KB", "3.2 MB").
fn fmt_size(w: &mut BufWriter<'_>, bytes: u32) {
    if bytes < 1024 {
        w.u32(bytes);
        w.str(" B");
        return;
    }
    let (unit, div) = if bytes < 1024 * 1024 {
        (" KB", 1024u32)
    } else {
        (" MB", 1024 * 1024)
    };
    let tenths = (u64::from(bytes) * 10 / u64::from(div)) as u32;
    w.u32(tenths / 10);
    if tenths < 1000 {
        w.str(".");
        w.u32(tenths % 10);
    }
    w.str(unit);
}

fn ext_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i > 0 => &name[i + 1..],
        _ => "",
    }
}

fn is_text_ext(ext: &str) -> bool {
    matches!(
        ext,
        "md" | "txt" | "cfg" | "log" | "ini" | "json" | "toml" | "rs" | "sh" | "csv"
    )
}

fn type_label(e: &Entry, lang: Lang) -> &'static str {
    match e.kind {
        Kind::Folder => tr(lang, "File folder", "Folder plikow"),
        Kind::App => tr(lang, "Application", "Aplikacja"),
        Kind::Device => tr(lang, "Device", "Urzadzenie"),
        Kind::Proc => tr(lang, "System info", "Informacje"),
        Kind::File => match ext_of(e.name()) {
            "md" => tr(lang, "Markdown", "Markdown"),
            "txt" => tr(lang, "Text document", "Dokument tekst."),
            "cfg" | "ini" | "toml" | "json" => tr(lang, "Settings file", "Plik ustawien"),
            "wav" => tr(lang, "WAV audio", "Dzwiek WAV"),
            "elf" | "exec" => tr(lang, "Program", "Program"),
            "dkex" => tr(lang, "Kernel extension", "Rozszerzenie"),
            "dylib" => tr(lang, "Library", "Biblioteka"),
            "img" | "bin" => tr(lang, "Binary image", "Obraz binarny"),
            _ => tr(lang, "File", "Plik"),
        },
    }
}

/// Draws `text` clipped to `max_w` pixels (with ".." when cut).
fn draw_clipped(c: &mut Canvas, x: i32, y: i32, text: &str, max_w: i32, color: u32) {
    if measure_ubuntu(text, 1) <= max_w {
        c.draw_text(x, y, text, color);
        return;
    }
    let dots = measure_ubuntu("..", 1);
    let mut end = text.len();
    while end > 0 {
        end -= 1;
        if !text.is_char_boundary(end) {
            continue;
        }
        if measure_ubuntu(&text[..end], 1) + dots <= max_w {
            break;
        }
    }
    c.draw_text(x, y, &text[..end], color);
    c.draw_text(x + measure_ubuntu(&text[..end], 1), y, "..", color);
}

/// 16 x 16 icon for `kind` at `(x, y)`, `scale` 1 or 2.
fn draw_kind_icon(c: &mut Canvas, x: i32, y: i32, kind: Kind, scale: i32) {
    let s = scale;
    match kind {
        Kind::Folder => {
            c.fill_rect(x + s, y + 2 * s, 6 * s, 3 * s, 0x00C9_9A2E);
            c.fill_rect(x, y + 4 * s, 16 * s, 11 * s, 0x00F2_C14E);
            c.fill_rect(x, y + 4 * s, 16 * s, s, 0x00FF_DD85);
        }
        Kind::App => {
            c.fill_rect(x + s, y + s, 14 * s, 14 * s, 0x002B_5FA8);
            c.draw_rect(x + s, y + s, 14 * s, 14 * s, 0x0083_BCFF);
            c.draw_arc_star(x + 8 * s, y + 8 * s, 5 * s, ACCENT_YELLOW, ACCENT);
        }
        Kind::Device => {
            c.fill_rect(x + 2 * s, y + 3 * s, 12 * s, 10 * s, 0x0062_6E80);
            for i in 0..4 {
                c.fill_rect(x + (3 + 3 * i) * s, y + s, s, 2 * s, 0x00B0_BAC8);
                c.fill_rect(x + (3 + 3 * i) * s, y + 13 * s, s, 2 * s, 0x00B0_BAC8);
            }
        }
        Kind::Proc => {
            c.fill_rect(x + 2 * s, y + s, 12 * s, 14 * s, 0x004A_3A78);
            c.draw_text(x + 5 * s, y + 2 * s, "i", 0x00E6_DCFF);
        }
        Kind::File => {
            c.fill_rect(x + 2 * s, y, 9 * s, 16 * s, 0x00F4_F1E8);
            c.fill_rect(x + 11 * s, y + 4 * s, 3 * s, 12 * s, 0x00F4_F1E8);
            c.fill_rect(x + 11 * s, y, 3 * s, 4 * s, 0x00B8_C2D0);
            for i in 0..4 {
                c.fill_rect(x + 4 * s, y + (6 + 2 * i) * s, 8 * s, s, 0x0094_A3B8);
            }
        }
    }
}

impl Explorer {
    pub const fn new() -> Self {
        Self {
            path: PathBuf::ROOT,
            entries: [Entry::EMPTY; MAX_ENTRIES],
            count: 0,
            truncated: false,
            sel: 0,
            scroll: 0,
            back: [PathBuf::ROOT; HISTORY],
            back_len: 0,
            fwd: [PathBuf::ROOT; HISTORY],
            fwd_len: 0,
            preview: [0; PREVIEW_MAX],
            preview_len: 0,
            error: false,
            last_click_ms: 0,
            last_click_idx: usize::MAX,
        }
    }

    pub fn selected(&self) -> Option<&Entry> {
        (self.sel < self.count).then(|| &self.entries[self.sel])
    }

    fn visible_rows() -> usize {
        ((LIST.h - HEADER_H - 4) / ROW_H) as usize
    }

    /// Re-reads the current folder.
    pub fn reload(&mut self, vfs: usize) {
        let mut buf = [0u8; 4096];
        self.count = 0;
        self.truncated = false;
        match libdelta::vfs_readdir(vfs, self.path.as_str(), &mut buf) {
            Ok(n) => {
                self.error = false;
                let text = core::str::from_utf8(&buf[..n]).unwrap_or("");
                for line in text.lines() {
                    if let Some(e) = parse_line(line) {
                        if self.count == MAX_ENTRIES {
                            self.truncated = true;
                            break;
                        }
                        self.entries[self.count] = e;
                        self.count += 1;
                    }
                }
            }
            Err(_) => self.error = true,
        }
        // Folders first, then alphabetical (insertion sort, n <= 64).
        for i in 1..self.count {
            let mut j = i;
            while j > 0 && self.entries[j - 1].sort_key() > self.entries[j].sort_key() {
                self.entries.swap(j - 1, j);
                j -= 1;
            }
        }
        self.sel = self.sel.min(self.count.saturating_sub(1));
        self.clamp_scroll();
        self.load_preview(vfs);
    }

    fn go(&mut self, vfs: usize, target: PathBuf, record: bool) {
        if record {
            if self.back_len == HISTORY {
                self.back.copy_within(1.., 0);
                self.back_len -= 1;
            }
            self.back[self.back_len] = self.path;
            self.back_len += 1;
            self.fwd_len = 0;
        }
        self.path = target;
        self.sel = 0;
        self.scroll = 0;
        self.reload(vfs);
    }

    pub fn navigate(&mut self, vfs: usize, path: &str) {
        if path != self.path.as_str() {
            self.go(vfs, PathBuf::from_str(path), true);
        }
    }

    pub fn up(&mut self, vfs: usize) {
        if self.path.as_str() != "/" {
            let p = self.path.parent();
            self.go(vfs, p, true);
        }
    }

    pub fn back(&mut self, vfs: usize) {
        if self.back_len > 0 {
            self.back_len -= 1;
            if self.fwd_len < HISTORY {
                self.fwd[self.fwd_len] = self.path;
                self.fwd_len += 1;
            }
            let p = self.back[self.back_len];
            self.go(vfs, p, false);
        }
    }

    pub fn forward(&mut self, vfs: usize) {
        if self.fwd_len > 0 {
            self.fwd_len -= 1;
            if self.back_len < HISTORY {
                self.back[self.back_len] = self.path;
                self.back_len += 1;
            }
            let p = self.fwd[self.fwd_len];
            self.go(vfs, p, false);
        }
    }

    /// Full path of the selected entry.
    pub fn selected_path(&self) -> Option<([u8; PATH_MAX], usize)> {
        let e = self.selected()?;
        let p = self.path.join(e.name())?;
        Some((p.buf, p.len))
    }

    /// Opens the selected entry: folders navigate, `.hsapp` bundles launch, text files open in
    /// Notes, anything else just refreshes the preview.
    pub fn open_selected(&mut self, vfs: usize) -> Action {
        let Some(e) = self.selected().copied() else {
            return Action::None;
        };
        let Some(target) = self.path.join(e.name()) else {
            return Action::None;
        };
        match e.kind {
            Kind::Folder => {
                self.go(vfs, target, true);
                Action::Redraw
            }
            Kind::App => match target.join("exec") {
                Some(exec) => Action::Launch(exec.buf, exec.len),
                None => Action::None,
            },
            Kind::File if is_text_ext(ext_of(e.name())) && e.size <= 512 => {
                Action::OpenNote(target.buf, target.len)
            }
            _ => {
                self.load_preview(vfs);
                Action::Redraw
            }
        }
    }

    fn load_preview(&mut self, vfs: usize) {
        self.preview_len = 0;
        let Some(e) = self.selected().copied() else {
            return;
        };
        let readable = match e.kind {
            Kind::File => is_text_ext(ext_of(e.name())) && e.size as usize <= PREVIEW_MAX,
            Kind::Proc => true,
            _ => false,
        };
        if !readable {
            return;
        }
        if let Some(p) = self.path.join(e.name())
            && let Ok(n) = libdelta::vfs_read_file(vfs, p.as_str(), &mut self.preview)
        {
            self.preview_len = n.min(PREVIEW_MAX);
        }
    }

    fn clamp_scroll(&mut self) {
        let vis = Self::visible_rows();
        if self.sel < self.scroll {
            self.scroll = self.sel;
        } else if self.sel >= self.scroll + vis {
            self.scroll = self.sel + 1 - vis;
        }
        self.scroll = self.scroll.min(self.count.saturating_sub(vis));
    }

    pub fn select(&mut self, vfs: usize, idx: usize) {
        if self.count == 0 {
            return;
        }
        let idx = idx.min(self.count - 1);
        if idx != self.sel {
            self.sel = idx;
            self.clamp_scroll();
            self.load_preview(vfs);
        }
    }

    pub fn move_sel(&mut self, vfs: usize, delta: i32) {
        let next = (self.sel as i64 + i64::from(delta)).max(0) as usize;
        self.select(vfs, next);
    }

    pub fn scroll_by(&mut self, delta: i32) {
        let max = self.count.saturating_sub(Self::visible_rows());
        self.scroll = ((self.scroll as i64 + i64::from(delta)).max(0) as usize).min(max);
    }

    /// Handles a left click in app-local coordinates.
    pub fn click(&mut self, vfs: usize, x: i32, y: i32, now_ms: u64) -> Action {
        if BTN_BACK.contains(x, y) {
            self.back(vfs);
            return Action::Redraw;
        }
        if BTN_FWD.contains(x, y) {
            self.forward(vfs);
            return Action::Redraw;
        }
        if BTN_UP.contains(x, y) {
            self.up(vfs);
            return Action::Redraw;
        }
        if BTN_REFRESH.contains(x, y) {
            self.reload(vfs);
            return Action::Redraw;
        }
        if BTN_OPEN.contains(x, y) {
            return self.open_selected(vfs);
        }
        if NAV.contains(x, y) {
            let row = ((y - NAV.y - 6) / NAV_ROW_H) as usize;
            if let Some((_, _, Some(path))) = NAV_ITEMS.get(row) {
                self.navigate(vfs, path);
                return Action::Redraw;
            }
            return Action::None;
        }
        let rows_y = LIST.y + HEADER_H + 2;
        if LIST.contains(x, y) && y >= rows_y {
            let idx = self.scroll + ((y - rows_y) / ROW_H) as usize;
            if idx >= self.count {
                return Action::None;
            }
            let double = idx == self.last_click_idx
                && now_ms.saturating_sub(self.last_click_ms) <= DOUBLE_CLICK_MS;
            self.last_click_ms = now_ms;
            self.last_click_idx = idx;
            self.select(vfs, idx);
            if double {
                self.last_click_idx = usize::MAX;
                return self.open_selected(vfs);
            }
            return Action::Redraw;
        }
        Action::None
    }

    pub fn render(&self, c: &mut Canvas, lang: Lang, status: &str) {
        // Toolbar: Back / Forward / Up + breadcrumb address bar.
        draw_button(c, BTN_BACK, "<", self.back_len > 0);
        draw_button(c, BTN_FWD, ">", self.fwd_len > 0);
        draw_button(c, BTN_UP, "^", self.path.as_str() != "/");
        panel(c, ADDRESS.x, ADDRESS.y, ADDRESS.w, ADDRESS.h, PANEL, BORDER);
        let mut crumbs = [0u8; 160];
        let mut cw = BufWriter::new(&mut crumbs);
        cw.str(tr(lang, "This device", "Ten komputer"));
        for seg in self.path.as_str().split('/').filter(|s| !s.is_empty()) {
            cw.str("  >  ");
            cw.str(seg);
        }
        draw_clipped(
            c,
            ADDRESS.x + 10,
            ADDRESS.y + 6,
            cw.as_str(),
            ADDRESS.w - 20,
            TEXT,
        );

        // Command bar.
        draw_button(c, BTN_OPEN, tr(lang, "Open", "Otworz"), false);
        draw_button(c, BTN_COPY, tr(lang, "Copy path", "Kopiuj sciezke"), false);
        draw_button(c, BTN_REFRESH, tr(lang, "Refresh", "Odswiez"), false);

        // Navigation pane.
        panel(c, NAV.x, NAV.y, NAV.w, NAV.h, PANEL, BORDER);
        for (i, (en, pl, path)) in NAV_ITEMS.iter().enumerate() {
            let y = NAV.y + 6 + i as i32 * NAV_ROW_H;
            let label = tr(lang, en, pl);
            match path {
                None => c.draw_text(NAV.x + 8, y + 4, label, MUTED),
                Some(p) => {
                    if *p == self.path.as_str() {
                        c.fill_rect(NAV.x + 4, y, NAV.w - 8, NAV_ROW_H - 2, PANEL_ALT);
                        c.fill_rect(NAV.x + 4, y, 2, NAV_ROW_H - 2, ACCENT);
                    }
                    let kind = match *p {
                        "/dev" => Kind::Device,
                        "/proc" => Kind::Proc,
                        "/system/apps" => Kind::App,
                        _ => Kind::Folder,
                    };
                    draw_kind_icon(c, NAV.x + 12, y + 3, kind, 1);
                    draw_clipped(c, NAV.x + 34, y + 4, label, NAV.w - 40, TEXT);
                }
            }
        }

        // Details view.
        panel(c, LIST.x, LIST.y, LIST.w, LIST.h, 0x0013_1926, BORDER);
        let hy = LIST.y + 4;
        c.draw_text(LIST.x + 32, hy, tr(lang, "Name", "Nazwa"), MUTED);
        c.draw_text(COL_TYPE_X, hy, tr(lang, "Type", "Typ"), MUTED);
        c.draw_text_right(COL_SIZE_R, hy, tr(lang, "Size", "Rozmiar"), MUTED);
        c.fill_rect(LIST.x + 4, LIST.y + HEADER_H, LIST.w - 8, 1, BORDER);
        c.fill_rect(COL_TYPE_X - 8, LIST.y + 4, 1, HEADER_H - 8, BORDER);

        let rows_y = LIST.y + HEADER_H + 2;
        if self.error {
            c.draw_text(
                LIST.x + 12,
                rows_y + 8,
                tr(
                    lang,
                    "This folder cannot be opened.",
                    "Nie mozna otworzyc folderu.",
                ),
                MUTED,
            );
        } else if self.count == 0 {
            c.draw_text(
                LIST.x + 12,
                rows_y + 8,
                tr(lang, "This folder is empty.", "Ten folder jest pusty."),
                MUTED,
            );
        }
        let vis = Self::visible_rows();
        for (row, idx) in (self.scroll..self.count).take(vis).enumerate() {
            let e = &self.entries[idx];
            let y = rows_y + row as i32 * ROW_H;
            if idx == self.sel {
                c.fill_rect(LIST.x + 3, y, LIST.w - 6, ROW_H - 1, 0x0026_3C5E);
                c.draw_rect(LIST.x + 3, y, LIST.w - 6, ROW_H - 1, ACCENT);
            }
            draw_kind_icon(c, LIST.x + 10, y + 2, e.kind, 1);
            draw_clipped(
                c,
                LIST.x + 32,
                y + 3,
                e.name(),
                COL_TYPE_X - LIST.x - 44,
                TEXT,
            );
            draw_clipped(c, COL_TYPE_X, y + 3, type_label(e, lang), 86, MUTED);
            if e.kind == Kind::File {
                let mut sz = [0u8; 16];
                let mut w = BufWriter::new(&mut sz);
                fmt_size(&mut w, e.size);
                c.draw_text_right(COL_SIZE_R, y + 3, w.as_str(), MUTED);
            }
        }
        // Scrollbar.
        if self.count > vis {
            let track_h = LIST.h - HEADER_H - 8;
            let thumb_h = (track_h * vis as i32 / self.count as i32).max(16);
            let max_scroll = (self.count - vis) as i32;
            let thumb_y = rows_y + (track_h - thumb_h) * self.scroll as i32 / max_scroll.max(1);
            c.fill_rect(LIST.x + LIST.w - 5, rows_y, 2, track_h, BORDER);
            c.fill_rect(LIST.x + LIST.w - 6, thumb_y, 4, thumb_h, ACCENT);
        }

        // Preview pane.
        panel(c, PREVIEW.x, PREVIEW.y, PREVIEW.w, PREVIEW.h, PANEL, BORDER);
        match self.selected() {
            Some(e) => {
                draw_kind_icon(c, PREVIEW.x + PREVIEW.w / 2 - 16, PREVIEW.y + 12, e.kind, 2);
                draw_clipped(
                    c,
                    PREVIEW.x + 10,
                    PREVIEW.y + 52,
                    e.name(),
                    PREVIEW.w - 20,
                    TEXT,
                );
                c.draw_text(PREVIEW.x + 10, PREVIEW.y + 72, type_label(e, lang), MUTED);
                if e.kind == Kind::File {
                    let mut sz = [0u8; 16];
                    let mut w = BufWriter::new(&mut sz);
                    fmt_size(&mut w, e.size);
                    c.draw_text(PREVIEW.x + 10, PREVIEW.y + 90, w.as_str(), MUTED);
                }
                c.fill_rect(PREVIEW.x + 8, PREVIEW.y + 110, PREVIEW.w - 16, 1, BORDER);
                let text = core::str::from_utf8(&self.preview[..self.preview_len]).unwrap_or("");
                let max_chars = ((PREVIEW.w - 20) / 8) as usize;
                let mut py = PREVIEW.y + 118;
                if text.is_empty() {
                    let hint = match e.kind {
                        Kind::Folder => tr(lang, "Double-click to open", "Dwuklik otwiera"),
                        Kind::App => tr(lang, "Double-click to run", "Dwuklik uruchamia"),
                        _ => tr(lang, "No preview", "Brak podgladu"),
                    };
                    c.draw_text(PREVIEW.x + 10, py, hint, MUTED);
                }
                for line in text.lines() {
                    if py > PREVIEW.y + PREVIEW.h - 18 {
                        break;
                    }
                    let mut end = line.len().min(max_chars);
                    while !line.is_char_boundary(end) {
                        end -= 1;
                    }
                    c.draw_mono_text(PREVIEW.x + 10, py, &line[..end], CYAN);
                    py += 15;
                }
            }
            None => {
                c.draw_text(
                    PREVIEW.x + 10,
                    PREVIEW.y + 14,
                    tr(lang, "Select a file to", "Wybierz plik, aby"),
                    MUTED,
                );
                c.draw_text(
                    PREVIEW.x + 10,
                    PREVIEW.y + 32,
                    tr(lang, "see its preview.", "zobaczyc podglad."),
                    MUTED,
                );
            }
        }

        // Status bar.
        let mut st = [0u8; 96];
        let mut w = BufWriter::new(&mut st);
        w.u32(self.count as u32);
        w.str(if self.truncated { "+ " } else { " " });
        w.str(tr(lang, "items", "elementow"));
        if let Some(e) = self.selected() {
            w.str("   |   ");
            w.str(tr(lang, "1 selected", "1 zaznaczony"));
            if e.kind == Kind::File {
                w.str(" (");
                fmt_size(&mut w, e.size);
                w.str(")");
            }
        }
        c.draw_text(12, STATUS_Y + 3, w.as_str(), MUTED);
        if !status.is_empty() {
            c.draw_text_right(630, STATUS_Y + 3, status, ACCENT);
        }
    }
}

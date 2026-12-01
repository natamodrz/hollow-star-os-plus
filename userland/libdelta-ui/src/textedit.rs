//! Fixed-capacity ASCII text editing model with a caret, anchor-based selection and vertical
//! scrolling, used by the Notes editor (and reusable by any `.hsapp` text field).
//!
//! The model is pure (no drawing): callers render lines from [`TextEdit::line_ranges`] and map
//! pointer positions to byte offsets with [`TextEdit::index_at`] using their font's `measure`.

/// Editable text buffer of at most `N` bytes.
#[derive(Clone, Copy)]
pub struct TextEdit<const N: usize> {
    buf: [u8; N],
    len: usize,
    cursor: usize,
    anchor: Option<usize>,
    /// First visible line (vertical scroll position).
    pub scroll: usize,
}

impl<const N: usize> Default for TextEdit<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> TextEdit<N> {
    pub const fn new() -> Self {
        Self {
            buf: [0; N],
            len: 0,
            cursor: 0,
            anchor: None,
            scroll: 0,
        }
    }

    pub fn text(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Mutable backing storage for loading a file directly; follow with [`Self::set_len`].
    pub fn storage_mut(&mut self) -> &mut [u8; N] {
        &mut self.buf
    }

    /// Sets the text length after filling [`Self::storage_mut`]; caret goes to the end.
    pub fn set_len(&mut self, len: usize) {
        self.len = len.min(N);
        self.cursor = self.len;
        self.anchor = None;
        self.scroll = 0;
    }

    pub fn clear(&mut self) {
        self.set_len(0);
    }

    /// Ordered selected byte range `(start, end)`, if a non-empty selection exists.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        (a != self.cursor).then(|| (a.min(self.cursor), a.max(self.cursor)))
    }

    pub fn selected_text(&self) -> Option<&[u8]> {
        self.selection().map(|(s, e)| &self.buf[s..e])
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.len;
    }

    pub fn clear_selection(&mut self) {
        self.anchor = None;
    }

    /// Deletes the selection; returns `true` if there was one.
    pub fn delete_selection(&mut self) -> bool {
        let Some((s, e)) = self.selection() else {
            self.anchor = None;
            return false;
        };
        self.buf.copy_within(e..self.len, s);
        self.len -= e - s;
        self.cursor = s;
        self.anchor = None;
        true
    }

    /// Inserts `data` at the caret (replacing any selection); returns bytes inserted.
    pub fn insert(&mut self, data: &[u8]) -> usize {
        self.delete_selection();
        let n = data.len().min(N - self.len);
        self.buf.copy_within(self.cursor..self.len, self.cursor + n);
        self.buf[self.cursor..self.cursor + n].copy_from_slice(&data[..n]);
        self.len += n;
        self.cursor += n;
        n
    }

    /// Deletes the selection, or the byte before the caret.
    pub fn backspace(&mut self) {
        if self.delete_selection() || self.cursor == 0 {
            return;
        }
        self.buf.copy_within(self.cursor..self.len, self.cursor - 1);
        self.len -= 1;
        self.cursor -= 1;
    }

    /// Moves the caret to `idx`; `extend` keeps/starts a selection from the previous caret.
    pub fn move_to(&mut self, idx: usize, extend: bool) {
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = idx.min(self.len);
    }

    pub fn move_left(&mut self) {
        match self.selection() {
            Some((s, _)) => self.move_to(s, false),
            None => self.move_to(self.cursor.saturating_sub(1), false),
        }
    }

    pub fn move_right(&mut self) {
        match self.selection() {
            Some((_, e)) => self.move_to(e, false),
            None => self.move_to(self.cursor + 1, false),
        }
    }

    /// Moves the caret one line up (`-1`) or down (`+1`), keeping the byte column.
    pub fn move_line(&mut self, delta: i32) {
        let (line, col) = self.cursor_line_col();
        let target = line as i64 + i64::from(delta);
        if target < 0 {
            self.move_to(0, false);
            return;
        }
        let dest = match self.line_ranges().nth(target as usize) {
            Some((s, e)) => s + col.min(e - s),
            None => self.len,
        };
        self.move_to(dest, false);
    }

    /// Byte ranges `[start, end)` of each `\n`-separated line (always at least one line).
    pub fn line_ranges(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        line_ranges(self.text())
    }

    pub fn line_count(&self) -> usize {
        self.text().iter().filter(|&&b| b == b'\n').count() + 1
    }

    /// `(line, byte column)` of the caret.
    pub fn cursor_line_col(&self) -> (usize, usize) {
        for (i, (s, e)) in self.line_ranges().enumerate() {
            if self.cursor >= s && self.cursor <= e {
                return (i, self.cursor - s);
            }
        }
        (0, 0)
    }

    /// Byte offset nearest to pixel `x` on visible line `line` (clamped to the last line), where
    /// `measure(prefix)` returns the rendered width of a line prefix.
    pub fn index_at(&self, line: usize, x: i32, measure: impl Fn(&[u8]) -> i32) -> usize {
        let Some((s, e)) = self.line_ranges().nth(line) else {
            return self.len;
        };
        if x <= 0 {
            return s;
        }
        let bytes = &self.buf[s..e];
        let mut prev_w = 0;
        for i in 1..=bytes.len() {
            let w = measure(&bytes[..i]);
            if x < (prev_w + w) / 2 {
                return s + i - 1;
            }
            prev_w = w;
        }
        e
    }

    /// Adjusts [`Self::scroll`] so the caret line is inside a `visible`-line viewport.
    pub fn ensure_cursor_visible(&mut self, visible: usize) {
        let visible = visible.max(1);
        let (line, _) = self.cursor_line_col();
        if line < self.scroll {
            self.scroll = line;
        } else if line >= self.scroll + visible {
            self.scroll = line + 1 - visible;
        }
    }

    /// Scrolls by `delta` lines, clamped to the document.
    pub fn scroll_by(&mut self, delta: i32, visible: usize) {
        let max = self.line_count().saturating_sub(visible.max(1));
        let next = (self.scroll as i64 + i64::from(delta)).clamp(0, max as i64);
        self.scroll = next as usize;
    }
}

/// Byte ranges `[start, end)` of each `\n`-separated line of `buf` (a trailing empty line is
/// included so the caret can sit after a final newline).
pub fn line_ranges(buf: &[u8]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut start = 0usize;
    let mut done = false;
    core::iter::from_fn(move || {
        if done {
            return None;
        }
        match buf[start..].iter().position(|&b| b == b'\n') {
            Some(rel) => {
                let r = (start, start + rel);
                start += rel + 1;
                Some(r)
            }
            None => {
                done = true;
                Some((start, buf.len()))
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(text: &[u8]) -> TextEdit<64> {
        let mut t = TextEdit::<64>::new();
        t.storage_mut()[..text.len()].copy_from_slice(text);
        t.set_len(text.len());
        t
    }

    #[test]
    fn insert_and_backspace_at_caret() {
        let mut t = edit(b"helo");
        t.move_to(3, false);
        t.insert(b"l");
        assert_eq!(t.text(), b"hello");
        assert_eq!(t.cursor(), 4);
        t.move_to(0, false);
        t.backspace();
        assert_eq!(t.text(), b"hello");
        t.move_to(5, false);
        t.backspace();
        assert_eq!(t.text(), b"hell");
    }

    #[test]
    fn selection_replace_delete_and_capacity() {
        let mut t = edit(b"one two three");
        t.move_to(4, false);
        t.move_to(7, true);
        assert_eq!(t.selected_text(), Some(&b"two"[..]));
        t.insert(b"2");
        assert_eq!(t.text(), b"one 2 three");
        t.select_all();
        t.backspace();
        assert!(t.is_empty());
        let mut small = TextEdit::<4>::new();
        assert_eq!(small.insert(b"abcdef"), 4);
        assert_eq!(small.text(), b"abcd");
    }

    #[test]
    fn arrows_collapse_selection_and_move_lines() {
        let mut t = edit(b"abc\nde\nfghij");
        t.move_to(1, false);
        t.move_to(5, true);
        t.move_left();
        assert_eq!((t.cursor(), t.selection()), (1, None));
        t.move_to(2, false);
        t.move_line(1);
        assert_eq!(t.cursor_line_col(), (1, 2));
        t.move_line(1);
        assert_eq!(t.cursor_line_col(), (2, 2));
        t.move_line(5);
        assert_eq!(t.cursor(), t.len());
        t.move_line(-9);
        assert_eq!(t.cursor(), 0);
    }

    #[test]
    fn index_at_uses_glyph_midpoints() {
        let t = edit(b"ab\ncd");
        let measure = |s: &[u8]| s.len() as i32 * 10;
        assert_eq!(t.index_at(0, 0, measure), 0);
        assert_eq!(t.index_at(0, 4, measure), 0);
        assert_eq!(t.index_at(0, 6, measure), 1);
        assert_eq!(t.index_at(0, 99, measure), 2);
        assert_eq!(t.index_at(1, 16, measure), 5);
        assert_eq!(t.index_at(7, 0, measure), 5);
    }

    #[test]
    fn scrolling_follows_caret() {
        let mut t = edit(b"1\n2\n3\n4\n5\n6");
        t.ensure_cursor_visible(3);
        assert_eq!(t.scroll, 3);
        t.move_to(0, false);
        t.ensure_cursor_visible(3);
        assert_eq!(t.scroll, 0);
        t.scroll_by(10, 3);
        assert_eq!(t.scroll, 3);
        t.scroll_by(-1, 3);
        assert_eq!(t.scroll, 2);
    }
}

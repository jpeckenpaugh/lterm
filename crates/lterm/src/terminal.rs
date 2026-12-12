//! Core `#![no_std]` terminal state machine and `ldlt-fiveseven` framebuffer rasterizer.

use crate::cell::{
    rgba, xterm_256_color, Cell, ATTR_BLINK, ATTR_BOLD, ATTR_DIM, ATTR_INVERSE, ATTR_ITALIC,
    ATTR_STRIKE, ATTR_UNDERLINE, DEFAULT_BG_RGBA, DEFAULT_FG_RGBA, PALETTE_16,
};
use crate::parser::{Parser, Perform};
use ldlt_fiveseven::{lookup_fiveseven, ADVANCE, GLYPH_H, GLYPH_W, LINE_H};

const RX_CAP: usize = 256;

/// A fixed-size ring buffer for host-to-guest UART input bytes.
pub struct RingBuffer<const N: usize> {
    buf: [u8; N],
    head: usize,
    tail: usize,
}

impl<const N: usize> RingBuffer<N> {
    pub const fn new() -> Self {
        Self {
            buf: [0; N],
            head: 0,
            tail: 0,
        }
    }

    pub fn push(&mut self, byte: u8) -> bool {
        let next = (self.head + 1) % N;
        if next == self.tail {
            return false;
        }
        self.buf[self.head] = byte;
        self.head = next;
        true
    }

    pub fn pop(&mut self) -> Option<u8> {
        if self.tail == self.head {
            return None;
        }
        let b = self.buf[self.tail];
        self.tail = (self.tail + 1) % N;
        Some(b)
    }
}

#[derive(Clone, Copy)]
struct CursorState {
    col: usize,
    row: usize,
    fg: u32,
    bg: u32,
    attrs: u8,
}

impl CursorState {
    const fn new() -> Self {
        Self {
            col: 0,
            row: 0,
            fg: DEFAULT_FG_RGBA,
            bg: DEFAULT_BG_RGBA,
            attrs: 0,
        }
    }
}

/// Trait for attaching `lterm` to a UART / serial console MMIO model.
pub trait SerialConsole {
    fn tx_push(&mut self, byte: u8);
    fn rx_pop(&mut self) -> Option<u8>;
}

/// `#![no_std]` VT100/ANSI terminal with fixed `COLS × ROWS` grid and `rgba8888` rasterizer.
pub struct Terminal<const COLS: usize, const ROWS: usize, const SCROLLBACK: usize = 512> {
    primary: [[Cell; COLS]; ROWS],
    alternate: [[Cell; COLS]; ROWS],
    use_alt: bool,

    scrollback: [[Cell; COLS]; SCROLLBACK],
    sb_head: usize,
    sb_len: usize,
    sb_limit: usize,
    view_offset: usize,

    cursor: CursorState,
    saved_cursor: CursorState,
    cursor_visible: bool,
    auto_wrap: bool,
    pending_wrap: bool,

    scroll_top: usize,
    scroll_bottom: usize,

    cols: usize,
    rows: usize,
    blink_on: bool,
    bracketed_paste: bool,
    mouse_reporting: bool,
    sgr_mouse: bool,
    palette: [u32; 16],

    dirty_rows: u64,
    prev_cursor: (usize, usize),
    bel_count: u32,
    selection: Option<(usize, usize, usize, usize)>,

    parser: Parser,
    rx: RingBuffer<RX_CAP>,
}

impl<const COLS: usize, const ROWS: usize, const SCROLLBACK: usize> Terminal<COLS, ROWS, SCROLLBACK> {
    pub const fn new() -> Self {
        Self {
            primary: [[Cell::BLANK; COLS]; ROWS],
            alternate: [[Cell::BLANK; COLS]; ROWS],
            use_alt: false,
            scrollback: [[Cell::ZERO; COLS]; SCROLLBACK],
            sb_head: 0,
            sb_len: 0,
            sb_limit: if SCROLLBACK < 512 { SCROLLBACK } else { 512 },
            view_offset: 0,
            cursor: CursorState::new(),
            saved_cursor: CursorState::new(),
            cursor_visible: true,
            auto_wrap: true,
            pending_wrap: false,
            scroll_top: 0,
            scroll_bottom: ROWS.saturating_sub(1),
            cols: COLS,
            rows: ROWS,
            blink_on: true,
            bracketed_paste: false,
            mouse_reporting: false,
            sgr_mouse: false,
            palette: PALETTE_16,
            dirty_rows: u64::MAX,
            prev_cursor: (0, 0),
            bel_count: 0,
            selection: None,
            parser: Parser::new(),
            rx: RingBuffer::new(),
        }
    }

    /// Feed a single guest `TX` byte into the VT100/ANSI parser.
    pub fn tx_push(&mut self, byte: u8) {
        let mut parser = core::mem::take(&mut self.parser);
        parser.advance(self, byte);
        self.parser = parser;
    }

    /// Feed a slice of guest `TX` bytes into the VT100/ANSI parser.
    pub fn write_bytes(&mut self, bytes: &[u8]) {
        let mut parser = core::mem::take(&mut self.parser);
        for &b in bytes {
            parser.advance(self, b);
        }
        self.parser = parser;
    }

    /// Push a host input byte into the guest `RX` ring buffer.
    pub fn rx_push(&mut self, byte: u8) -> bool {
        self.rx.push(byte)
    }

    /// Push a slice of host input bytes into the guest `RX` ring buffer.
    pub fn rx_push_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            let _ = self.rx.push(b);
        }
    }

    /// Pop the next host input byte for the guest UART `RX` register.
    pub fn rx_pop(&mut self) -> Option<u8> {
        self.rx.pop()
    }

    /// Returns `true` if a BEL (`\x07`) was received since the last check.
    pub fn take_bel(&mut self) -> bool {
        if self.bel_count > 0 {
            self.bel_count = 0;
            true
        } else {
            false
        }
    }

    /// Resize the active terminal viewport, clamped to `1..=COLS` and `1..=ROWS`.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let old_cols = self.cols;
        let old_rows = self.rows;
        let new_cols = cols.clamp(1, COLS);
        let new_rows = rows.clamp(1, ROWS);

        if new_cols != old_cols {
            let mut last_active_row = 0usize;
            for r in 0..old_rows {
                if self.primary[r][..old_cols]
                    .iter()
                    .any(|c| c.ch != b' ' as u32 && c.ch != 0)
                {
                    last_active_row = r;
                }
            }
            last_active_row = last_active_row.max(self.cursor.row.min(old_rows.saturating_sub(1)));

            let mut new_primary = [[Cell::BLANK; COLS]; ROWS];
            let mut out_row = 0usize;
            let mut new_cursor_row = 0usize;
            let mut new_cursor_col = 0usize;

            for r in 0..=last_active_row {
                let mut last_non_blank = 0usize;
                for c in 0..old_cols {
                    if self.primary[r][c].ch != b' ' as u32 && self.primary[r][c].ch != 0 {
                        last_non_blank = c + 1;
                    }
                }

                if last_non_blank == 0 {
                    if out_row >= new_rows {
                        if self.sb_limit > 0 {
                            self.scrollback[self.sb_head] = new_primary[0];
                            self.sb_head = (self.sb_head + 1) % SCROLLBACK;
                            self.sb_len = (self.sb_len + 1).min(self.sb_limit);
                        }
                        for sr in 0..new_rows - 1 {
                            new_primary[sr] = new_primary[sr + 1];
                        }
                        new_primary[new_rows - 1] = [Cell::BLANK; COLS];
                        out_row = new_rows - 1;
                    }
                    if r == self.cursor.row {
                        new_cursor_row = out_row;
                        new_cursor_col = self.cursor.col.min(new_cols - 1);
                    }
                    out_row += 1;
                } else {
                    let mut start = 0usize;
                    while start < last_non_blank {
                        let end = (start + new_cols).min(last_non_blank);
                        if out_row >= new_rows {
                            if self.sb_limit > 0 {
                                self.scrollback[self.sb_head] = new_primary[0];
                                self.sb_head = (self.sb_head + 1) % SCROLLBACK;
                                self.sb_len = (self.sb_len + 1).min(self.sb_limit);
                            }
                            for sr in 0..new_rows - 1 {
                                new_primary[sr] = new_primary[sr + 1];
                            }
                            new_primary[new_rows - 1] = [Cell::BLANK; COLS];
                            out_row = new_rows - 1;
                        }
                        let len = end - start;
                        new_primary[out_row][..len]
                            .copy_from_slice(&self.primary[r][start..end]);
                        if r == self.cursor.row
                            && self.cursor.col >= start
                            && (self.cursor.col < end || end == last_non_blank)
                        {
                            new_cursor_row = out_row;
                            new_cursor_col = (self.cursor.col - start).min(new_cols - 1);
                        }
                        out_row += 1;
                        start = end;
                    }
                }
            }

            self.primary = new_primary;
            self.cursor.row = new_cursor_row.min(new_rows - 1);
            self.cursor.col = new_cursor_col.min(new_cols - 1);
        } else {
            self.cursor.col = self.cursor.col.min(new_cols - 1);
            self.cursor.row = self.cursor.row.min(new_rows - 1);
        }

        self.cols = new_cols;
        self.rows = new_rows;
        self.scroll_top = self.scroll_top.min(self.rows - 1);
        self.scroll_bottom = self.rows - 1;
        self.pending_wrap = false;
        self.mark_all_dirty();
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Set the blink phase (`true` = visible, `false` = hidden) for cursor and SGR blink.
    pub fn set_blink(&mut self, on: bool) {
        if self.blink_on != on {
            self.blink_on = on;
            self.mark_row_dirty(self.cursor.row);
            for r in 0..self.rows {
                if self.grid()[r][..self.cols]
                    .iter()
                    .any(|c| (c.attrs & ATTR_BLINK) != 0)
                {
                    self.mark_row_dirty(r);
                }
            }
        }
    }

    /// Set the maximum scrollback history lines (clamped to `0..=SCROLLBACK`).
    pub fn set_scrollback_limit(&mut self, limit: usize) {
        self.sb_limit = limit.min(SCROLLBACK);
        if self.sb_len > self.sb_limit {
            self.sb_len = self.sb_limit;
        }
        if self.view_offset > self.sb_len {
            self.view_offset = self.sb_len;
        }
        self.mark_all_dirty();
    }

    /// Scroll the viewport (`delta > 0` scrolls up into history, `delta < 0` scrolls down).
    pub fn scroll_view(&mut self, delta: isize) {
        if self.use_alt {
            return;
        }
        let next = if delta >= 0 {
            self.view_offset.saturating_add(delta as usize).min(self.sb_len)
        } else {
            self.view_offset.saturating_sub((-delta) as usize)
        };
        if next != self.view_offset {
            self.view_offset = next;
            self.mark_all_dirty();
        }
    }

    /// Jump back to the live bottom of the terminal.
    pub fn scroll_to_bottom(&mut self) {
        if self.view_offset != 0 {
            self.view_offset = 0;
            self.mark_all_dirty();
        }
    }

    /// Set the active visual selection range (normalized automatically) and redraw.
    pub fn set_selection(&mut self, c0: usize, r0: usize, c1: usize, r1: usize) {
        let (sc, sr, ec, er) = if r0 < r1 || (r0 == r1 && c0 <= c1) {
            (c0, r0, c1, r1)
        } else {
            (c1, r1, c0, r0)
        };
        self.selection = Some((sc, sr, ec, er));
        self.mark_all_dirty();
    }

    /// Clear the active visual selection and redraw.
    pub fn clear_selection(&mut self) {
        if self.selection.take().is_some() {
            self.mark_all_dirty();
        }
    }

    #[inline]
    fn is_selected(&self, col: usize, row: usize) -> bool {
        let Some((sc, sr, ec, er)) = self.selection else {
            return false;
        };
        if row < sr || row > er {
            return false;
        }
        if sr == er {
            col >= sc && col <= ec
        } else if row == sr {
            col >= sc
        } else if row == er {
            col <= ec
        } else {
            true
        }
    }

    /// Mark all rows dirty so the next `render_rgba8888` redraws the entire screen.
    pub fn mark_all_dirty(&mut self) {
        self.dirty_rows = u64::MAX;
    }

    /// Returns `true` if DECSET `?2004` bracketed paste mode is enabled.
    pub fn is_bracketed_paste(&self) -> bool {
        self.bracketed_paste
    }

    /// Push pasted bytes into the host-to-guest `rx` buffer, wrapping with
    /// `\x1b[200~` ... `\x1b[201~` when bracketed paste mode is active.
    pub fn paste_bytes(&mut self, bytes: &[u8]) {
        if self.bracketed_paste {
            self.rx_push_bytes(b"\x1b[200~");
            self.rx_push_bytes(bytes);
            self.rx_push_bytes(b"\x1b[201~");
        } else {
            self.rx_push_bytes(bytes);
        }
    }

    /// Returns `true` if DECSET `?1000` mouse reporting is enabled.
    pub fn is_mouse_reporting(&self) -> bool {
        self.mouse_reporting
    }

    /// Returns `true` if DECSET `?1006` SGR mouse encoding is enabled.
    pub fn is_sgr_mouse(&self) -> bool {
        self.sgr_mouse
    }

    /// Encode a mouse event into `rx` using SGR (`?1006`) format `\x1b[<{btn};{col};{row}M/m`
    /// when mouse reporting (`?1000`) and SGR mouse (`?1006`) are enabled.
    /// `col` and `row` are 0-based grid coordinates.
    pub fn mouse_event(&mut self, btn: u8, col: usize, row: usize, pressed: bool) {
        if !self.mouse_reporting || !self.sgr_mouse {
            return;
        }
        self.rx_push_bytes(b"\x1b[<");
        self.push_decimal_reply(btn as usize);
        self.rx_push(b';');
        self.push_decimal_reply(col + 1);
        self.rx_push(b';');
        self.push_decimal_reply(row + 1);
        self.rx_push(if pressed { b'M' } else { b'm' });
    }

    /// Return the visible [`Cell`] at 0-based `(col, row)`, accounting for `view_offset`.
    pub fn cell_at(&self, col: usize, row: usize) -> Option<Cell> {
        if col >= self.cols || row >= self.rows {
            return None;
        }
        let view_row: &[Cell; COLS] = if !self.use_alt && self.view_offset > 0 {
            if row < self.view_offset {
                let sb_idx = (self.sb_head + SCROLLBACK - (self.view_offset - row)) % SCROLLBACK;
                &self.scrollback[sb_idx]
            } else {
                &self.primary[row - self.view_offset]
            }
        } else {
            &self.grid()[row]
        };
        Some(view_row[col])
    }

    /// Copy UTF-8 text from `(start_col, start_row)` to `(end_col, end_row)` (inclusive,
    /// 0-based) into `out`, trimming trailing spaces per line and separating lines with `\n`.
    /// Returns the number of bytes written.
    pub fn copy_range(
        &self,
        start_col: usize,
        start_row: usize,
        end_col: usize,
        end_row: usize,
        out: &mut [u8],
    ) -> usize {
        if self.cols == 0 || self.rows == 0 || out.is_empty() {
            return 0;
        }
        let (sc, sr, ec, er) = if (start_row, start_col) <= (end_row, end_col) {
            (start_col, start_row, end_col, end_row)
        } else {
            (end_col, end_row, start_col, start_row)
        };
        let sr = sr.min(self.rows - 1);
        let er = er.min(self.rows - 1);

        let mut written = 0;
        let mut utf8_buf = [0u8; 4];

        for row in sr..=er {
            let c_start = if row == sr { sc.min(self.cols - 1) } else { 0 };
            let c_end = if row == er {
                ec.min(self.cols - 1)
            } else {
                self.cols - 1
            };

            let mut last_non_space = c_start;
            let mut has_non_space = false;
            for col in c_start..=c_end {
                if let Some(cell) = self.cell_at(col, row) {
                    if cell.ch != 0 && cell.ch != b' ' as u32 {
                        last_non_space = col;
                        has_non_space = true;
                    }
                }
            }

            if has_non_space {
                for col in c_start..=last_non_space {
                    if let Some(cell) = self.cell_at(col, row) {
                        if cell.ch == 0 {
                            continue;
                        }
                        let ch = char::from_u32(cell.ch).unwrap_or(' ');
                        let encoded = ch.encode_utf8(&mut utf8_buf).as_bytes();
                        if written + encoded.len() > out.len() {
                            return written;
                        }
                        out[written..written + encoded.len()].copy_from_slice(encoded);
                        written += encoded.len();
                    }
                }
            }

            if row < er {
                if written >= out.len() {
                    return written;
                }
                out[written] = b'\n';
                written += 1;
            }
        }
        written
    }

    /// Set a custom 16-color ANSI palette (`0xAABBGGRR` format) and mark all rows dirty.
    pub fn set_palette(&mut self, palette: [u32; 16]) {
        self.palette = palette;
        self.cursor.fg = palette[7];
        self.cursor.bg = palette[0];
        self.mark_all_dirty();
    }

    #[inline]
    fn grid(&self) -> &[[Cell; COLS]; ROWS] {
        if self.use_alt {
            &self.alternate
        } else {
            &self.primary
        }
    }

    #[inline]
    fn grid_mut(&mut self) -> &mut [[Cell; COLS]; ROWS] {
        if self.use_alt {
            &mut self.alternate
        } else {
            &mut self.primary
        }
    }

    #[inline]
    fn mark_row_dirty(&mut self, row: usize) {
        if row < 64 {
            self.dirty_rows |= 1u64 << row;
        }
    }

    fn clear_row(&mut self, row: usize) {
        if row < ROWS {
            let blank = Cell {
                ch: b' ' as u32,
                fg: self.cursor.fg,
                bg: self.cursor.bg,
                attrs: 0,
            };
            self.grid_mut()[row] = [blank; COLS];
            self.mark_row_dirty(row);
        }
    }

    fn scroll_up(&mut self, count: usize) {
        let top = self.scroll_top;
        let bottom = self.scroll_bottom.min(ROWS.saturating_sub(1));
        if top >= bottom || count == 0 {
            return;
        }
        let n = count.min(bottom - top + 1);
        if !self.use_alt && top == 0 && self.sb_limit > 0 {
            for r in 0..n {
                self.scrollback[self.sb_head] = self.primary[r];
                self.sb_head = (self.sb_head + 1) % SCROLLBACK;
                if self.sb_len < self.sb_limit {
                    self.sb_len += 1;
                }
            }
        }
        for r in top..=bottom - n {
            let src = self.grid()[r + n];
            self.grid_mut()[r] = src;
            self.mark_row_dirty(r);
        }
        for r in (bottom + 1 - n)..=bottom {
            self.clear_row(r);
        }
    }

    fn scroll_down(&mut self, count: usize) {
        let top = self.scroll_top;
        let bottom = self.scroll_bottom.min(ROWS.saturating_sub(1));
        if top >= bottom || count == 0 {
            return;
        }
        let n = count.min(bottom - top + 1);
        for r in (top + n..=bottom).rev() {
            let src = self.grid()[r - n];
            self.grid_mut()[r] = src;
            self.mark_row_dirty(r);
        }
        for r in top..top + n {
            self.clear_row(r);
        }
    }

    fn line_feed(&mut self) {
        self.pending_wrap = false;
        if self.cursor.row == self.scroll_bottom {
            self.scroll_up(1);
        } else if self.cursor.row + 1 < ROWS {
            self.cursor.row += 1;
        }
    }

    fn is_combining_mark(ch: u32) -> bool {
        matches!(
            ch,
            0x0300..=0x036F
                | 0x1AB0..=0x1AFF
                | 0x1DC0..=0x1DFF
                | 0x200B..=0x200D
                | 0x20D0..=0x20FF
                | 0xFE00..=0xFE0F
                | 0xFE20..=0xFE2F
        )
    }

    fn is_wide_char(ch: u32) -> bool {
        matches!(
            ch,
            0x1100..=0x115F
                | 0x2E80..=0x303E
                | 0x3040..=0x9FFF
                | 0xAC00..=0xD7AF
                | 0xF900..=0xFAFF
                | 0xFE10..=0xFE19
                | 0xFE30..=0xFE6F
                | 0xFF00..=0xFF60
                | 0xFFE0..=0xFFE6
                | 0x1F300..=0x1FAFF
                | 0x20000..=0x2FFFF
        )
    }

    fn put_char(&mut self, ch: u32) {
        if Self::is_combining_mark(ch) {
            return;
        }

        let wide = Self::is_wide_char(ch);

        if self.pending_wrap || (wide && self.cursor.col + 1 >= self.cols) {
            self.pending_wrap = false;
            if self.auto_wrap {
                self.cursor.col = 0;
                self.line_feed();
            }
        }

        let r = self.cursor.row;
        let c = self.cursor.col;
        if r < ROWS && c < COLS {
            let cell = Cell {
                ch,
                fg: self.cursor.fg,
                bg: self.cursor.bg,
                attrs: self.cursor.attrs,
            };
            self.grid_mut()[r][c] = cell;
            if wide && c + 1 < self.cols && c + 1 < COLS {
                self.grid_mut()[r][c + 1] = Cell {
                    ch: 0,
                    fg: self.cursor.fg,
                    bg: self.cursor.bg,
                    attrs: self.cursor.attrs,
                };
            }
            self.mark_row_dirty(r);
        }

        let step = if wide { 2 } else { 1 };
        if self.cursor.col + step < self.cols {
            self.cursor.col += step;
        } else {
            self.pending_wrap = true;
        }
    }

    fn apply_sgr(&mut self, params: &[u16]) {
        if params.is_empty() {
            self.cursor.fg = self.palette[7];
            self.cursor.bg = self.palette[0];
            self.cursor.attrs = 0;
            return;
        }
        let mut i = 0;
        while i < params.len() {
            let p = params[i];
            match p {
                0 => {
                    self.cursor.fg = self.palette[7];
                    self.cursor.bg = self.palette[0];
                    self.cursor.attrs = 0;
                }
                1 => self.cursor.attrs |= ATTR_BOLD,
                2 => self.cursor.attrs |= ATTR_DIM,
                3 => self.cursor.attrs |= ATTR_ITALIC,
                4 => self.cursor.attrs |= ATTR_UNDERLINE,
                5 => self.cursor.attrs |= ATTR_BLINK,
                7 => self.cursor.attrs |= ATTR_INVERSE,
                9 => self.cursor.attrs |= ATTR_STRIKE,
                22 => self.cursor.attrs &= !(ATTR_BOLD | ATTR_DIM),
                23 => self.cursor.attrs &= !ATTR_ITALIC,
                24 => self.cursor.attrs &= !ATTR_UNDERLINE,
                25 => self.cursor.attrs &= !ATTR_BLINK,
                27 => self.cursor.attrs &= !ATTR_INVERSE,
                29 => self.cursor.attrs &= !ATTR_STRIKE,
                30..=37 => self.cursor.fg = self.palette[(p - 30) as usize],
                38 => {
                    if i + 2 < params.len() && params[i + 1] == 5 {
                        self.cursor.fg = xterm_256_color(params[i + 2] as u8);
                        i += 2;
                    } else if i + 4 < params.len() && params[i + 1] == 2 {
                        self.cursor.fg = rgba(
                            params[i + 2] as u8,
                            params[i + 3] as u8,
                            params[i + 4] as u8,
                            0xFF,
                        );
                        i += 4;
                    }
                }
                39 => self.cursor.fg = self.palette[7],
                40..=47 => self.cursor.bg = self.palette[(p - 40) as usize],
                48 => {
                    if i + 2 < params.len() && params[i + 1] == 5 {
                        self.cursor.bg = xterm_256_color(params[i + 2] as u8);
                        i += 2;
                    } else if i + 4 < params.len() && params[i + 1] == 2 {
                        self.cursor.bg = rgba(
                            params[i + 2] as u8,
                            params[i + 3] as u8,
                            params[i + 4] as u8,
                            0xFF,
                        );
                        i += 4;
                    }
                }
                49 => self.cursor.bg = self.palette[0],
                90..=97 => self.cursor.fg = self.palette[(p - 90 + 8) as usize],
                100..=107 => self.cursor.bg = self.palette[(p - 100 + 8) as usize],
                _ => {}
            }
            i += 1;
        }
    }

    fn push_decimal_reply(&mut self, mut val: usize) {
        let mut buf = [0u8; 10];
        let mut i = 0;
        if val == 0 {
            let _ = self.rx.push(b'0');
            return;
        }
        while val > 0 && i < buf.len() {
            buf[i] = b'0' + (val % 10) as u8;
            val /= 10;
            i += 1;
        }
        while i > 0 {
            i -= 1;
            let _ = self.rx.push(buf[i]);
        }
    }

    /// Render dirty rows (and cursor overlay) into a linear `rgba8888` (`0xAABBGGRR`) buffer.
    ///
    /// `stride_px` is the width of the framebuffer in pixels (typically `COLS * 6 * scale`).
    /// `scale` must be `>= 1`.
    pub fn render_rgba8888(&mut self, fb: &mut [u32], stride_px: usize, scale: usize) {
        let scale = scale.max(1);
        let advance = ADVANCE as usize;
        let line_h = LINE_H as usize;
        let glyph_w = GLYPH_W as usize;
        let glyph_h = GLYPH_H as usize;
        let cell_w = advance * scale;
        let cell_h = line_h * scale;

        // Ensure previous and current cursor rows are redrawn so cursor movement leaves no trail.
        self.mark_row_dirty(self.prev_cursor.1);
        self.mark_row_dirty(self.cursor.row);

        let dirty = self.dirty_rows;
        self.dirty_rows = 0;

        for row in 0..self.rows {
            if row < 64 && (dirty & (1u64 << row)) == 0 {
                continue;
            }
            let y0 = row * cell_h;
            let view_row: &[Cell; COLS] = if !self.use_alt && self.view_offset > 0 {
                if row < self.view_offset {
                    let sb_idx = (self.sb_head + SCROLLBACK - (self.view_offset - row)) % SCROLLBACK;
                    &self.scrollback[sb_idx]
                } else {
                    &self.primary[row - self.view_offset]
                }
            } else {
                &self.grid()[row]
            };
            for col in 0..self.cols {
                let cell = view_row[col];
                let is_cursor = self.cursor_visible
                    && self.blink_on
                    && self.view_offset == 0
                    && row == self.cursor.row
                    && col == self.cursor.col;

                let inv = ((cell.attrs & ATTR_INVERSE) != 0)
                    ^ is_cursor
                    ^ self.is_selected(col, row);
                let (fg_color, bg_color) = if inv {
                    (cell.bg, cell.fg)
                } else {
                    (cell.fg, cell.bg)
                };
                let blink_hidden = (cell.attrs & ATTR_BLINK) != 0 && !self.blink_on;

                let (glyph, dy) = if blink_hidden {
                    ([0u8; 7], 0usize)
                } else if let Some(tg) = lookup_fiveseven(cell.ch) {
                    (tg.rows, tg.dy as usize)
                } else {
                    ([0u8; 7], 0usize)
                };
                let underline = (cell.attrs & ATTR_UNDERLINE) != 0;
                let strike = (cell.attrs & ATTR_STRIKE) != 0;
                let italic = (cell.attrs & ATTR_ITALIC) != 0;

                let x0 = col * cell_w;

                for gy in 0..line_h {
                    let row_bits = if gy >= dy && gy < dy + glyph_h {
                        glyph[gy - dy]
                    } else {
                        0
                    };
                    for gx in 0..advance {
                        let src_gx = if italic && gy < line_h / 2 {
                            if gx > 0 { Some(gx - 1) } else { None }
                        } else {
                            Some(gx)
                        };
                        let mut lit = if let Some(sgx) = src_gx {
                            if sgx < glyph_w && gy >= dy && gy < dy + glyph_h {
                                (row_bits & (1 << (glyph_w - 1 - sgx))) != 0
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if underline && gy == line_h - 1 {
                            lit = true;
                        }
                        if strike && gy == glyph_h / 2 {
                            lit = true;
                        }
                        let px_color = if lit { fg_color } else { bg_color };

                        let py_base = y0 + gy * scale;
                        let px_base = x0 + gx * scale;
                        for sy in 0..scale {
                            let row_off = (py_base + sy) * stride_px + px_base;
                            if row_off + scale <= fb.len() {
                                for sx in 0..scale {
                                    fb[row_off + sx] = px_color;
                                }
                            }
                        }
                    }
                }
            }
        }

        if !self.use_alt && self.view_offset > 0 && self.sb_len > 0 && self.cols > 0 && self.rows > 0 {
            let total_h = self.rows * cell_h;
            let total_lines = self.sb_len + self.rows;
            let pill_h = (self.rows * total_h / total_lines)
                .max(4 * scale)
                .min(total_h);
            let pill_y = (self.sb_len - self.view_offset) * (total_h - pill_h) / self.sb_len;
            let pill_w = (2 * scale).min(3 * scale).max(2);
            let fb_w = self.cols * cell_w;
            let x_start = fb_w.saturating_sub(pill_w);
            let pill_color = rgba(0x88, 0x92, 0xA4, 0xFF);
            for py in pill_y..(pill_y + pill_h).min(total_h) {
                let row_off = py * stride_px;
                for px in x_start..fb_w {
                    if row_off + px < fb.len() {
                        fb[row_off + px] = pill_color;
                    }
                }
            }
        }

        self.prev_cursor = (self.cursor.col, self.cursor.row);
    }
}

impl<const COLS: usize, const ROWS: usize, const SCROLLBACK: usize> Default
    for Terminal<COLS, ROWS, SCROLLBACK>
{
    fn default() -> Self {
        Self::new()
    }
}

impl<const COLS: usize, const ROWS: usize, const SCROLLBACK: usize> Perform
    for Terminal<COLS, ROWS, SCROLLBACK>
{
    fn print(&mut self, ch: u32) {
        self.put_char(ch);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\r' => {
                self.cursor.col = 0;
                self.pending_wrap = false;
            }
            b'\n' => {
                self.line_feed();
            }
            0x08 => {
                self.pending_wrap = false;
                self.cursor.col = self.cursor.col.saturating_sub(1);
            }
            b'\t' => {
                self.pending_wrap = false;
                let next_tab = (self.cursor.col + 8) & !7;
                self.cursor.col = next_tab.min(COLS.saturating_sub(1));
            }
            0x07 => {
                self.bel_count = self.bel_count.saturating_add(1);
            }
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, byte: u8) {
        match byte {
            b'7' => self.saved_cursor = self.cursor,
            b'8' => {
                self.cursor = self.saved_cursor;
                self.pending_wrap = false;
            }
            b'M' => {
                // Reverse Index
                if self.cursor.row == self.scroll_top {
                    self.scroll_down(1);
                } else {
                    self.cursor.row = self.cursor.row.saturating_sub(1);
                }
            }
            b'c' => {
                // RIS (Full Reset)
                *self = Self::new();
            }
            _ => {}
        }
    }

    fn csi_dispatch(
        &mut self,
        params: &[u16],
        private: bool,
        _intermediate: Option<u8>,
        final_byte: u8,
    ) {
        let p0 = params.first().copied().unwrap_or(0);
        let p1 = params.get(1).copied().unwrap_or(0);
        let n = (p0 as usize).max(1);

        if private {
            match final_byte {
                b'h' => {
                    for &p in params {
                        match p {
                            25 => self.cursor_visible = true,
                            7 => self.auto_wrap = true,
                            1000 => self.mouse_reporting = true,
                            1006 => self.sgr_mouse = true,
                            2004 => self.bracketed_paste = true,
                            1049 => {
                                self.saved_cursor = self.cursor;
                                self.use_alt = true;
                                self.alternate = [[Cell::BLANK; COLS]; ROWS];
                                self.mark_all_dirty();
                            }
                            _ => {}
                        }
                    }
                }
                b'l' => {
                    for &p in params {
                        match p {
                            25 => self.cursor_visible = false,
                            7 => self.auto_wrap = false,
                            1000 => self.mouse_reporting = false,
                            1006 => self.sgr_mouse = false,
                            2004 => self.bracketed_paste = false,
                            1049 => {
                                self.use_alt = false;
                                self.cursor = self.saved_cursor;
                                self.mark_all_dirty();
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            return;
        }

        match final_byte {
            b'H' | b'f' => {
                let row = (p0 as usize).saturating_sub(1).min(ROWS.saturating_sub(1));
                let col = (p1 as usize).saturating_sub(1).min(COLS.saturating_sub(1));
                self.cursor.row = row;
                self.cursor.col = col;
                self.pending_wrap = false;
            }
            b'A' => {
                self.cursor.row = self.cursor.row.saturating_sub(n);
                self.pending_wrap = false;
            }
            b'B' => {
                self.cursor.row = (self.cursor.row + n).min(ROWS.saturating_sub(1));
                self.pending_wrap = false;
            }
            b'C' => {
                self.cursor.col = (self.cursor.col + n).min(COLS.saturating_sub(1));
                self.pending_wrap = false;
            }
            b'D' => {
                self.cursor.col = self.cursor.col.saturating_sub(n);
                self.pending_wrap = false;
            }
            b'E' => {
                self.cursor.row = (self.cursor.row + n).min(ROWS.saturating_sub(1));
                self.cursor.col = 0;
                self.pending_wrap = false;
            }
            b'F' => {
                self.cursor.row = self.cursor.row.saturating_sub(n);
                self.cursor.col = 0;
                self.pending_wrap = false;
            }
            b'G' => {
                self.cursor.col = (p0 as usize).saturating_sub(1).min(COLS.saturating_sub(1));
                self.pending_wrap = false;
            }
            b'd' => {
                self.cursor.row = (p0 as usize).saturating_sub(1).min(ROWS.saturating_sub(1));
                self.pending_wrap = false;
            }
            b's' => self.saved_cursor = self.cursor,
            b'u' => {
                self.cursor = self.saved_cursor;
                self.pending_wrap = false;
            }
            b'r' => {
                let top = (p0 as usize).saturating_sub(1).min(ROWS.saturating_sub(1));
                let bottom = if p1 == 0 {
                    ROWS.saturating_sub(1)
                } else {
                    (p1 as usize).saturating_sub(1).min(ROWS.saturating_sub(1))
                };
                if top < bottom {
                    self.scroll_top = top;
                    self.scroll_bottom = bottom;
                }
                self.cursor.row = 0;
                self.cursor.col = 0;
                self.pending_wrap = false;
            }
            b'S' => self.scroll_up(n),
            b'T' => self.scroll_down(n),
            b'L' => {
                let r = self.cursor.row;
                let bottom = self.scroll_bottom.min(ROWS.saturating_sub(1));
                if r >= self.scroll_top && r <= bottom {
                    let count = n.min(bottom - r + 1);
                    for row in (r + count..=bottom).rev() {
                        let src = self.grid()[row - count];
                        self.grid_mut()[row] = src;
                        self.mark_row_dirty(row);
                    }
                    for row in r..r + count {
                        self.clear_row(row);
                    }
                }
            }
            b'M' => {
                let r = self.cursor.row;
                let bottom = self.scroll_bottom.min(ROWS.saturating_sub(1));
                if r >= self.scroll_top && r <= bottom {
                    let count = n.min(bottom - r + 1);
                    for row in r..=bottom - count {
                        let src = self.grid()[row + count];
                        self.grid_mut()[row] = src;
                        self.mark_row_dirty(row);
                    }
                    for row in (bottom + 1 - count)..=bottom {
                        self.clear_row(row);
                    }
                }
            }
            b'@' => {
                let r = self.cursor.row;
                let c = self.cursor.col;
                if r < ROWS && c < COLS {
                    let count = n.min(COLS - c);
                    for col in (c + count..COLS).rev() {
                        self.grid_mut()[r][col] = self.grid()[r][col - count];
                    }
                    for col in c..c + count {
                        self.grid_mut()[r][col] = Cell::BLANK;
                    }
                    self.mark_row_dirty(r);
                }
            }
            b'P' => {
                let r = self.cursor.row;
                let c = self.cursor.col;
                if r < ROWS && c < COLS {
                    let count = n.min(COLS - c);
                    for col in c..COLS - count {
                        self.grid_mut()[r][col] = self.grid()[r][col + count];
                    }
                    for col in (COLS - count)..COLS {
                        self.grid_mut()[r][col] = Cell::BLANK;
                    }
                    self.mark_row_dirty(r);
                }
            }
            b'X' => {
                let r = self.cursor.row;
                let c = self.cursor.col;
                if r < ROWS && c < COLS {
                    let end = (c + n).min(COLS);
                    for col in c..end {
                        self.grid_mut()[r][col] = Cell::BLANK;
                    }
                    self.mark_row_dirty(r);
                }
            }
            b'J' => match p0 {
                0 => {
                    let r = self.cursor.row;
                    let c = self.cursor.col;
                    for col in c..COLS {
                        self.grid_mut()[r][col] = Cell::BLANK;
                    }
                    self.mark_row_dirty(r);
                    for row in (r + 1)..ROWS {
                        self.clear_row(row);
                    }
                }
                1 => {
                    let r = self.cursor.row;
                    let c = self.cursor.col;
                    for row in 0..r {
                        self.clear_row(row);
                    }
                    for col in 0..=c.min(COLS.saturating_sub(1)) {
                        self.grid_mut()[r][col] = Cell::BLANK;
                    }
                    self.mark_row_dirty(r);
                }
                2 | 3 => {
                    for row in 0..ROWS {
                        self.clear_row(row);
                    }
                }
                _ => {}
            },
            b'K' => {
                let r = self.cursor.row;
                let c = self.cursor.col;
                match p0 {
                    0 => {
                        for col in c..COLS {
                            self.grid_mut()[r][col] = Cell::BLANK;
                        }
                    }
                    1 => {
                        for col in 0..=c.min(COLS.saturating_sub(1)) {
                            self.grid_mut()[r][col] = Cell::BLANK;
                        }
                    }
                    2 => {
                        self.clear_row(r);
                    }
                    _ => {}
                }
                self.mark_row_dirty(r);
            }
            b'm' => self.apply_sgr(params),
            b'n' => {
                if p0 == 6 {
                    let _ = self.rx.push(0x1B);
                    let _ = self.rx.push(b'[');
                    self.push_decimal_reply(self.cursor.row + 1);
                    let _ = self.rx.push(b';');
                    self.push_decimal_reply(self.cursor.col + 1);
                    let _ = self.rx.push(b'R');
                }
            }
            b'c' => {
                for &b in b"\x1b[?1;2c" {
                    let _ = self.rx.push(b);
                }
            }
            b't' => {
                if p0 == 18 {
                    let _ = self.rx.push(0x1B);
                    let _ = self.rx.push(b'[');
                    let _ = self.rx.push(b'8');
                    let _ = self.rx.push(b';');
                    self.push_decimal_reply(self.rows);
                    let _ = self.rx.push(b';');
                    self.push_decimal_reply(self.cols);
                    let _ = self.rx.push(b't');
                }
            }
            _ => {}
        }
    }
}

impl<const COLS: usize, const ROWS: usize, const SCROLLBACK: usize> SerialConsole
    for Terminal<COLS, ROWS, SCROLLBACK>
{
    fn tx_push(&mut self, byte: u8) {
        self.tx_push(byte);
    }

    fn rx_pop(&mut self) -> Option<u8> {
        self.rx_pop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_reflows_long_lines() {
        let mut term: Terminal<10, 4, 8> = Terminal::new();
        for b in b"abcdefgh" {
            term.tx_push(*b);
        }
        term.resize(4, 4);
        assert_eq!(term.primary[0][0].ch, b'a' as u32);
        assert_eq!(term.primary[0][3].ch, b'd' as u32);
        assert_eq!(term.primary[1][0].ch, b'e' as u32);
        assert_eq!(term.primary[1][3].ch, b'h' as u32);
    }
}

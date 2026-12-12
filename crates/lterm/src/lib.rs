#![cfg_attr(not(test), no_std)]

pub mod cell;
pub mod input;
pub mod parser;
pub mod terminal;

pub use cell::{Cell, PALETTE_16};
pub use input::{encode_key, Key};
pub use parser::Parser;
pub use terminal::{SerialConsole, Terminal};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_text_and_sgr_render() {
        let mut term = Terminal::<80, 24>::new();
        term.write_bytes(b"\x1b[32mHello\x1b[0m, \x1b[1;34mLodolite!\x1b[0m\r\n");
        let w = 80 * 6;
        let h = 24 * 8;
        let mut fb = vec![0u32; w * h];
        term.render_rgba8888(&mut fb, w, 1);

        // Verify framebuffer has non-background pixels rendered on row 0.
        let bg = PALETTE_16[0];
        assert!(fb[..w * 8].iter().any(|&px| px != bg));
    }

    #[test]
    fn rx_ring_buffer_and_dsr() {
        let mut term = Terminal::<80, 24>::new();
        term.write_bytes(b"\x1b[5;10H\x1b[6n");
        let mut reply = Vec::new();
        while let Some(b) = term.rx_pop() {
            reply.push(b);
        }
        assert_eq!(reply, b"\x1b[5;10R");
    }

    #[test]
    fn bracketed_paste_and_sgr_mouse() {
        let mut term = Terminal::<80, 24>::new();
        assert!(!term.is_bracketed_paste());
        term.write_bytes(b"\x1b[?2004h");
        assert!(term.is_bracketed_paste());
        term.paste_bytes(b"hi");
        let mut rx = Vec::new();
        while let Some(b) = term.rx_pop() {
            rx.push(b);
        }
        assert_eq!(rx, b"\x1b[200~hi\x1b[201~");

        term.write_bytes(b"\x1b[?2004l");
        assert!(!term.is_bracketed_paste());
        term.paste_bytes(b"ok");
        rx.clear();
        while let Some(b) = term.rx_pop() {
            rx.push(b);
        }
        assert_eq!(rx, b"ok");

        term.write_bytes(b"\x1b[?1000h\x1b[?1006h");
        assert!(term.is_mouse_reporting());
        assert!(term.is_sgr_mouse());
        term.mouse_event(0, 9, 4, true);
        term.mouse_event(0, 9, 4, false);
        rx.clear();
        while let Some(b) = term.rx_pop() {
            rx.push(b);
        }
        assert_eq!(rx, b"\x1b[<0;10;5M\x1b[<0;10;5m");
    }

    #[test]
    fn selection_copy_and_wide_combining() {
        let mut term = Terminal::<80, 24>::new();
        // "e\u{0301}中A" -> 'e' (col 0), combining mark skipped, '中' (col 1..2), 'A' (col 3)
        term.write_bytes("e\u{0301}中A\r\nhello".as_bytes());
        assert_eq!(term.cell_at(0, 0).unwrap().ch, 'e' as u32);
        assert_eq!(term.cell_at(1, 0).unwrap().ch, '中' as u32);
        assert_eq!(term.cell_at(2, 0).unwrap().ch, 0);
        assert_eq!(term.cell_at(3, 0).unwrap().ch, 'A' as u32);

        let mut buf = [0u8; 64];
        let n = term.copy_range(0, 0, 4, 1, &mut buf);
        assert_eq!(&buf[..n], "e中A\nhello".as_bytes());
    }

    #[test]
    fn strike_italic_palette_and_scrollbar() {
        let mut term = Terminal::<80, 24, 64>::new();
        term.write_bytes(b"\x1b[3;9mX\x1b[23;29mY");
        let c0 = term.cell_at(0, 0).unwrap();
        assert_ne!(c0.attrs & cell::ATTR_ITALIC, 0);
        assert_ne!(c0.attrs & cell::ATTR_STRIKE, 0);
        let c1 = term.cell_at(1, 0).unwrap();
        assert_eq!(c1.attrs & (cell::ATTR_ITALIC | cell::ATTR_STRIKE), 0);

        let mut custom = PALETTE_16;
        custom[0] = cell::rgba(1, 2, 3, 255);
        custom[2] = cell::rgba(10, 20, 30, 255);
        term.set_palette(custom);
        term.write_bytes(b"\x1b[32mG");
        let cg = term.cell_at(2, 0).unwrap();
        assert_eq!(cg.fg, cell::rgba(10, 20, 30, 255));

        // Scrollback indicator
        for _ in 0..30 {
            term.write_bytes(b"line\r\n");
        }
        term.scroll_view(5);
        let w = 80 * 6;
        let h = 24 * 8;
        let mut fb = vec![0u32; w * h];
        term.render_rgba8888(&mut fb, w, 1);
        let pill_color = cell::rgba(0x88, 0x92, 0xA4, 0xFF);
        assert!(fb.iter().any(|&px| px == pill_color));
    }
}

//! Key-to-VT100 byte sequence encoder for host/browser input.

/// Logical key events translated into VT100/ANSI byte sequences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(u8),
    Ctrl(u8),
    Enter,
    Backspace,
    Tab,
    Escape,
    ArrowUp,
    ArrowDown,
    ArrowRight,
    ArrowLeft,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
}

/// Encode a [`Key`] into its VT100 byte sequence, returning the slice of `buf` written.
pub fn encode_key<'a>(key: Key, buf: &'a mut [u8; 8]) -> &'a [u8] {
    match key {
        Key::Char(b) => {
            buf[0] = b;
            &buf[..1]
        }
        Key::Ctrl(b) => {
            let upper = b.to_ascii_uppercase();
            if upper.is_ascii_uppercase() {
                buf[0] = upper - b'A' + 1;
                &buf[..1]
            } else {
                &buf[..0]
            }
        }
        Key::Enter => {
            buf[0] = b'\r';
            &buf[..1]
        }
        Key::Backspace => {
            buf[0] = 0x7F;
            &buf[..1]
        }
        Key::Tab => {
            buf[0] = b'\t';
            &buf[..1]
        }
        Key::Escape => {
            buf[0] = 0x1B;
            &buf[..1]
        }
        Key::ArrowUp => {
            buf[..3].copy_from_slice(b"\x1b[A");
            &buf[..3]
        }
        Key::ArrowDown => {
            buf[..3].copy_from_slice(b"\x1b[B");
            &buf[..3]
        }
        Key::ArrowRight => {
            buf[..3].copy_from_slice(b"\x1b[C");
            &buf[..3]
        }
        Key::ArrowLeft => {
            buf[..3].copy_from_slice(b"\x1b[D");
            &buf[..3]
        }
        Key::Home => {
            buf[..3].copy_from_slice(b"\x1b[H");
            &buf[..3]
        }
        Key::End => {
            buf[..3].copy_from_slice(b"\x1b[F");
            &buf[..3]
        }
        Key::PageUp => {
            buf[..4].copy_from_slice(b"\x1b[5~");
            &buf[..4]
        }
        Key::PageDown => {
            buf[..4].copy_from_slice(b"\x1b[6~");
            &buf[..4]
        }
        Key::Delete => {
            buf[..4].copy_from_slice(b"\x1b[3~");
            &buf[..4]
        }
    }
}

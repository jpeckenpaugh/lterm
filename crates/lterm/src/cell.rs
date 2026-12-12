//! Character cell representation, 16/256-color ANSI palettes, and TrueColor (`rgba8888`).

/// Attribute bitflags for a terminal cell.
pub const ATTR_BOLD: u8 = 1 << 0;
pub const ATTR_DIM: u8 = 1 << 1;
pub const ATTR_UNDERLINE: u8 = 1 << 2;
pub const ATTR_INVERSE: u8 = 1 << 3;
pub const ATTR_BLINK: u8 = 1 << 4;
pub const ATTR_ITALIC: u8 = 1 << 5;
pub const ATTR_STRIKE: u8 = 1 << 6;

/// Pack `(r, g, b, a)` into little-endian `rgba8888` (`0xAABBGGRR`),
/// matching HTML5 `<canvas>` `ImageData` byte order `[R, G, B, A]`.
#[inline]
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    ((a as u32) << 24) | ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
}

/// Standard 16-color ANSI palette in `0xAABBGGRR` format.
pub const PALETTE_16: [u32; 16] = [
    rgba(0x10, 0x12, 0x16, 0xFF), // 0: Black
    rgba(0xCC, 0x3E, 0x44, 0xFF), // 1: Red
    rgba(0x5A, 0xB9, 0x62, 0xFF), // 2: Green
    rgba(0xDB, 0xA8, 0x43, 0xFF), // 3: Yellow
    rgba(0x4C, 0x8E, 0xDA, 0xFF), // 4: Blue
    rgba(0xB2, 0x67, 0xE6, 0xFF), // 5: Magenta
    rgba(0x46, 0xB8, 0xC2, 0xFF), // 6: Cyan
    rgba(0xD4, 0xD7, 0xDD, 0xFF), // 7: White
    rgba(0x54, 0x5A, 0x66, 0xFF), // 8: Bright Black (Gray)
    rgba(0xF0, 0x68, 0x6E, 0xFF), // 9: Bright Red
    rgba(0x82, 0xD9, 0x89, 0xFF), // 10: Bright Green
    rgba(0xF5, 0xCA, 0x6E, 0xFF), // 11: Bright Yellow
    rgba(0x78, 0xB4, 0xF5, 0xFF), // 12: Bright Blue
    rgba(0xCE, 0x91, 0xF7, 0xFF), // 13: Bright Magenta
    rgba(0x6E, 0xDC, 0xE6, 0xFF), // 14: Bright Cyan
    rgba(0xFF, 0xFF, 0xFF, 0xFF), // 15: Bright White
];

pub const DEFAULT_FG_RGBA: u32 = PALETTE_16[7];
pub const DEFAULT_BG_RGBA: u32 = PALETTE_16[0];

#[inline]
const fn cube_level(v: u8) -> u8 {
    if v == 0 {
        0
    } else {
        55 + v * 40
    }
}

/// Convert an xterm-256 palette index (`0..=255`) into `0xAABBGGRR`.
#[inline]
pub const fn xterm_256_color(idx: u8) -> u32 {
    if idx < 16 {
        PALETTE_16[idx as usize]
    } else if idx < 232 {
        let n = idx - 16;
        let r = n / 36;
        let g = (n % 36) / 6;
        let b = n % 6;
        rgba(cube_level(r), cube_level(g), cube_level(b), 0xFF)
    } else {
        let gray = 8 + (idx - 232) * 10;
        rgba(gray, gray, gray, 0xFF)
    }
}

/// A single character cell in the terminal grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: u32,
    pub fg: u32,
    pub bg: u32,
    pub attrs: u8,
}

impl Cell {
    pub const ZERO: Self = Self {
        ch: 0,
        fg: 0,
        bg: 0,
        attrs: 0,
    };

    pub const BLANK: Self = Self {
        ch: b' ' as u32,
        fg: DEFAULT_FG_RGBA,
        bg: DEFAULT_BG_RGBA,
        attrs: 0,
    };
}

impl Default for Cell {
    fn default() -> Self {
        Self::BLANK
    }
}

#![no_std]
#![allow(static_mut_refs)]

use lterm::Terminal;

const MAX_COLS: usize = 132;
const MAX_ROWS: usize = 43;
const MAX_SCROLLBACK: usize = 256;
const SCALE: usize = 2;
const MAX_FB_W: usize = MAX_COLS * 6 * SCALE;
const MAX_FB_H: usize = MAX_ROWS * 10 * SCALE;

static mut TERM: Terminal<MAX_COLS, MAX_ROWS, MAX_SCROLLBACK> = Terminal::new();
static mut FB: [u32; MAX_FB_W * MAX_FB_H] = [0; MAX_FB_W * MAX_FB_H];

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}

#[no_mangle]
pub extern "C" fn fb_ptr() -> *const u32 {
    unsafe { FB.as_ptr() }
}

#[no_mangle]
pub extern "C" fn fb_width() -> usize {
    unsafe { TERM.cols() * 6 * SCALE }
}

#[no_mangle]
pub extern "C" fn fb_height() -> usize {
    unsafe { TERM.rows() * 10 * SCALE }
}

#[no_mangle]
pub extern "C" fn init() {
    unsafe {
        TERM.resize(80, 24);
        TERM.write_bytes(
            b"\x1b[2J\x1b[H\
            \x1b[1;36mLodolite Terminal\x1b[0m (\x1b[33mlterm\x1b[0m) - #![no_std] VT100/ANSI + ldlt-fiveseven\r\n\
            \x1b[90m--------------------------------------------------------------------------------\x1b[0m\r\n\
            \r\n\
            16-color SGR + 256-color + 24-bit TrueColor:\r\n  \
            \x1b[40m  \x1b[41m  \x1b[42m  \x1b[43m  \x1b[44m  \x1b[45m  \x1b[46m  \x1b[47m  \x1b[0m  \
            \x1b[48;2;255;80;80m \x1b[48;2;255;140;60m \x1b[48;2;255;210;60m \x1b[48;2;120;220;100m \x1b[48;2;70;200;200m \x1b[48;2;80;140;255m \x1b[48;2;170;100;240m \x1b[48;2;240;90;180m \x1b[0m\r\n  \
            \x1b[100m  \x1b[101m  \x1b[102m  \x1b[103m  \x1b[104m  \x1b[105m  \x1b[106m  \x1b[107m  \x1b[0m  \
            \x1b[38;5;208m256\x1b[0m / \x1b[38;2;120;220;255mTrueColor\x1b[0m\r\n\
            \r\n\
            Try \x1b[1mhelp\x1b[0m, \x1b[1mcolors\x1b[0m, \x1b[1mutf8\x1b[0m, \x1b[1mtop\x1b[0m, \x1b[1mresize 100 30\x1b[0m, \x1b[1mdmesg\x1b[0m, or \x1b[1mclear\x1b[0m.\r\n\
            \r\n\
            \x1b[1;32mlterm\x1b[0m:\x1b[1;34m~\x1b[0m$ ",
        );
        TERM.render_rgba8888(&mut FB, fb_width(), SCALE);
    }
}

#[no_mangle]
pub extern "C" fn resize(cols: usize, rows: usize) {
    unsafe {
        TERM.resize(cols, rows);
    }
}

#[no_mangle]
pub extern "C" fn set_blink(on: u32) {
    unsafe {
        TERM.set_blink(on != 0);
    }
}

#[no_mangle]
pub extern "C" fn tx_write(ptr: *const u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let slice = unsafe { core::slice::from_raw_parts(ptr, len) };
    unsafe {
        TERM.write_bytes(slice);
    }
}

#[no_mangle]
pub extern "C" fn rx_push(byte: u8) {
    unsafe {
        let _ = TERM.rx_push(byte);
    }
}

#[no_mangle]
pub extern "C" fn rx_pop() -> i32 {
    unsafe {
        match TERM.rx_pop() {
            Some(b) => b as i32,
            None => -1,
        }
    }
}

#[no_mangle]
pub extern "C" fn take_bel() -> u32 {
    unsafe {
        if TERM.take_bel() {
            1
        } else {
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn set_scrollback_limit(limit: usize) {
    unsafe {
        TERM.set_scrollback_limit(limit);
    }
}

#[no_mangle]
pub extern "C" fn scroll_view(delta: isize) {
    unsafe {
        TERM.scroll_view(delta);
    }
}

#[no_mangle]
pub extern "C" fn scroll_to_bottom() {
    unsafe {
        TERM.scroll_to_bottom();
    }
}

#[no_mangle]
pub extern "C" fn set_selection(c0: usize, r0: usize, c1: usize, r1: usize) {
    unsafe {
        TERM.set_selection(c0, r0, c1, r1);
    }
}

#[no_mangle]
pub extern "C" fn clear_selection() {
    unsafe {
        TERM.clear_selection();
    }
}

#[no_mangle]
pub extern "C" fn render() {
    unsafe {
        TERM.render_rgba8888(&mut FB, fb_width(), SCALE);
    }
}

#[no_mangle]
pub extern "C" fn is_bracketed_paste() -> u32 {
    unsafe {
        if TERM.is_bracketed_paste() {
            1
        } else {
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn paste_bytes(ptr: *const u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let slice = unsafe { core::slice::from_raw_parts(ptr, len) };
    unsafe {
        TERM.paste_bytes(slice);
    }
}

#[no_mangle]
pub extern "C" fn is_mouse_reporting() -> u32 {
    unsafe {
        if TERM.is_mouse_reporting() {
            1
        } else {
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn mouse_event(btn: u8, col: usize, row: usize, pressed: u32) {
    unsafe {
        TERM.mouse_event(btn, col, row, pressed != 0);
    }
}

#[no_mangle]
pub extern "C" fn copy_range(
    start_col: usize,
    start_row: usize,
    end_col: usize,
    end_row: usize,
    out_ptr: *mut u8,
    out_cap: usize,
) -> usize {
    if out_ptr.is_null() || out_cap == 0 {
        return 0;
    }
    let out = unsafe { core::slice::from_raw_parts_mut(out_ptr, out_cap) };
    unsafe { TERM.copy_range(start_col, start_row, end_col, end_row, out) }
}

#[no_mangle]
pub extern "C" fn set_palette(ptr: *const u32) {
    if ptr.is_null() {
        return;
    }
    let slice = unsafe { core::slice::from_raw_parts(ptr, 16) };
    let mut pal = [0u32; 16];
    pal.copy_from_slice(slice);
    unsafe {
        TERM.set_palette(pal);
    }
}

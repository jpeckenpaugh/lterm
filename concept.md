# `#![no_std]` VT100 / ANSI Serial Console & `rgba8888` Framebuffer Appliance

A zero-dependency, `#![no_std]` Rust VT100/ANSI terminal emulator and software framebuffer rasterizer designed to attach to any byte-stream console—from bare-metal UART peripherals and microcontroller monitors to a full Linux kernel (`ttyAMA0` / `ttyS0` / `earlycon`) booting inside an emulated machine.

* **Bitmap Font Crate:** [`ldlt-fiveseven`](https://crates.io/crates/ldlt-fiveseven)
* **Framebuffer Hypervisor Reference:** [wasm-fb.livive.net](https://wasm-fb.livive.net/) ([github.com/jpeckenpaugh/wasm-fb-livive-net](https://github.com/jpeckenpaugh/wasm-fb-livive-net))
* **ARMv7 Emulation Target:** [arm-rs.livive.net](https://arm-rs.livive.net/) ([github.com/jpeckenpaugh/arm-rs-livive-net](https://github.com/jpeckenpaugh/arm-rs-livive-net))

---

## Design Goals

When booting a Linux kernel (`vexpress` / ARMv7 / RISC-V) or an interactive BusyBox shell inside a WebAssembly or bare-metal hypervisor, the host only exposes a raw bidirectional byte pipe (`TX`/`RX` UART or `read`/`write` stream). Rather than relying on DOM text layers or JavaScript terminal emulators (`xterm.js`), this console implements the entire terminal state machine and pixel rasterizer in `#![no_std]` Rust:

* **Zero external runtime dependencies:** No `std`, no allocator (`alloc`-free fixed-grid memory), no external font assets, and no JS UI wrappers.
* **Kernel-ready VT100/ANSI semantics:** Handles Linux `dmesg` boot logs, `getty`/BusyBox prompts, `vi`/`top`/`less` full-screen cursor addressing, and SGR color output out of the box.
* **Deterministic `rgba8888` output:** Blits directly into a caller-supplied linear pixel buffer suitable for HTML5 `<canvas>` (`ImageData`), WASI/WebGPU textures, or bare-metal linear framebuffers.

---

## Architecture

### 1. Byte-Stream VT100 / ANSI Parser (`#![no_std]` FSM)
Feeds arbitrary `u8` chunks from a guest UART or `stdout` pipe into a deterministic finite state machine (`Ground` → `Escape` → `CsiEntry` / `CsiParam` / `CsiIntermediate` → `OscString` / `DcsIgnore`):

* **Control Characters (C0):**
  * `\r` (CR), `\n` (LF with scroll-region handling), `\x08` (BS), `\t` (8-column tab stops), `\x07` (BEL hook).
* **CSI Sequences (`\x1b[...`):**
  * **Cursor Positioning:** `H` / `f` (`CUP`), `A`/`B`/`C`/`D` (`CUU`/`CUD`/`CUF`/`CUB`), `E`/`F` (`CNL`/`CPL`), `G` (`CHA`), `d` (`VPA`), `s`/`u` (save/restore cursor).
  * **Viewport & Scrolling:** `r` (`DECSTBM` top/bottom scroll margins), `S`/`T` (`SU`/`SD`), `L`/`M` (`IL`/`DL`), `@`/`P`/`X` (`ICH`/`DCH`/`ECH`).
  * **Erasing:** `J` (`ED` — clear below, above, or entire screen `2J`), `K` (`EL` — clear to EOL, BOL, or whole line `2K`).
  * **Attributes (`SGR` / `m`):** Reset (`0`), bold/bright (`1`), dim (`2`), underline (`4`), reverse video (`7`), 16-color standard/bright foreground (`30–37`, `90–97`) and background (`40–47`, `100–107`), plus default reset (`39`, `49`).
  * **Private Modes (`DECSET` / `DECRST`):** `?25h`/`?25l` (cursor visibility), `?1049h`/`?1049l` (alternate screen buffer for full-screen TUIs like `vi` or `htop`), `?7h`/`?7l` (auto-wrap).
  * **Device Queries:** `6n` (`DSR` cursor position report `\x1b[{row};{col}R`) and `c` (`DA` primary device attributes) so Linux `resize` and terminal probes work cleanly.
* **Stray Escape Hygiene:** Silently consumes unhandled `OSC` (`\x1b]...\x07` / `\x1b\\`) and `DCS` strings so non-VT100 host/guest metadata never corrupts the screen grid.

### 2. Fixed Character Cell Grid (`COLS × ROWS`)
Maintains a statically sized cell array (e.g., `80×24`, `80×25`, or `132×43`) plus an optional alternate screen buffer:

* **Compact Cell Layout:** `ch: u8` (ASCII glyph index), `fg: u8` (4-bit palette index), `bg: u8` (4-bit palette index), and `attrs: u8` (`BOLD | UNDERLINE | INVERSE`).
* **Per-Row Dirty Bitmask:** Tracks modified rows in a `u64` bitmask (`1 << row`) so only changed lines are re-rasterized on each frame tick.

### 3. `ldlt-fiveseven` Bitmap Framebuffer Rasterizer
Pairs the cell grid with [`ldlt-fiveseven`](https://crates.io/crates/ldlt-fiveseven) to render crisp, pixel-aligned glyphs into a linear `rgba8888` (`&mut [u32]`) framebuffer:

* **5×7 Bit-Packed Glyphs:** Uses `ldlt-fiveseven`'s `#![no_std]` glyph bitmap definitions on a `6×8` or `6×9` character cell (5px glyph + 1px horizontal advance, 7px height + 1–2px line leading/underline row).
* **Integer Scaling (`1×`, `2×`, `3×`):**
  * `80×24` at `1×` (`6×8` cell) → `480 × 192` px
  * `80×24` at `2×` (`12×16` cell) → `960 × 384` px
  * `80×25` at `2×` (`12×16` cell) → `960 × 400` px
* **Cursor Overlay:** Composites an inverted block or bottom-row underline cursor at `(cursor_col, cursor_row)` without mutating the underlying character cell.

### 4. Host Input & UART Integration
* **Key-to-VT100 Encoder:** Translates browser/host key events into standard VT100 byte sequences (`ArrowUp` → `\x1b[A`, `Home` → `\x1b[H`, `Delete` → `\x1b[3~`, `Ctrl+A..Z` → `0x01..0x1A`) pushed into a lock-free `RX` ring buffer.
* **Non-Blocking UART Poll:** Exposes `rx_pop() -> Option<u8>` and `tx_push(byte: u8)` traits so any CPU emulator's PL011 / 16550A UART MMIO model can attach directly without modifying guest kernel drivers.

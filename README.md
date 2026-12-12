# Lodolite Terminal (`lterm`)

A zero-dependency, `#![no_std]` Rust VT100/ANSI terminal emulator and `rgba8888` software framebuffer rasterizer. Supports 256/TrueColor, UTF-8, scrollback, resize reflow, and SGR mouse/bracketed paste—built to attach to bare-metal UARTs, OS kernels, or WASM hypervisors.

## Workspace Layout

- `crates/lterm` — Pure `#![no_std]` (`alloc`-free) VT100/ANSI state machine, `ldlt-fiveseven` bitmap rasterizer, and `SerialConsole` trait.
- `crates/lterm-wasm` — `#![no_std]` WebAssembly (`wasm32-unknown-unknown`) `cdylib` exposing the `rgba8888` framebuffer.
- `demo/` — Zero-bundler Web Terminal (`lterm.js` + `index.html`).

## Quick Start

```sh
# Run core unit tests
cargo test -p lterm

# Build WASM demo
cargo build -p lterm-wasm --target wasm32-unknown-unknown --release
cp target/wasm32-unknown-unknown/release/lterm_wasm.wasm demo/lterm_wasm.wasm

# Serve the Web Terminal locally
python3 -m http.server 8080 --directory demo
```

Open **http://localhost:8080** in your browser.

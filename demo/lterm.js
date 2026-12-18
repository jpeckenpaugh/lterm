/**
 * Lodolite Terminal (lterm) — Zero-dependency WebAssembly <canvas> wrapper.
 */
export class Lterm {
  constructor(canvas, { wasmUrl = "lterm_wasm.wasm", onCommand = null } = {}) {
    this.canvas = canvas;
    this.ctx = canvas.getContext("2d");
    this.wasmUrl = wasmUrl;
    this.onCommand = onCommand;

    this.encoder = new TextEncoder();
    this.decoder = new TextDecoder();

    this.wasm = null;
    this.mem = null;
    this.fbPtr = 0;
    this.fbW = 0;
    this.fbH = 0;
    this.imageData = null;
    this.scratchPtr = 0;

    this.lineBuf = "";
    this.isDragging = false;
    this.selStart = null;
    this.selEnd = null;
    this.blinkTimer = null;
    this.ttsEnabled = false;
    this.liveRegion = this._createLiveRegion();
  }

  _createLiveRegion() {
    this.canvas.setAttribute("role", "application");
    this.canvas.setAttribute("aria-label", "Lodolite Terminal");
    const el = document.createElement("div");
    el.setAttribute("role", "log");
    el.setAttribute("aria-live", "polite");
    el.setAttribute("aria-atomic", "false");
    el.style.cssText =
      "position:absolute;width:1px;height:1px;padding:0;margin:-1px;overflow:hidden;clip:rect(0,0,0,0);white-space:nowrap;border:0;";
    this.canvas.parentNode?.insertBefore(el, this.canvas.nextSibling);
    return el;
  }

  async init() {
    const resp = await fetch(this.wasmUrl);
    const { instance } = await WebAssembly.instantiateStreaming(resp, {});
    this.wasm = instance.exports;
    this.mem = this.wasm.memory;

    const oldPages = this.mem.grow(1);
    this.scratchPtr = oldPages * 65536;

    this.wasm.init();
    this._syncCanvasSize();
    this.flushFrame();
    this.canvas.focus();

    let blinkState = true;
    this.blinkTimer = setInterval(() => {
      blinkState = !blinkState;
      this.wasm.set_blink(blinkState ? 1 : 0);
      this.flushFrame();
    }, 530);

    this._bindEvents();
  }

  _syncCanvasSize() {
    this.fbPtr = this.wasm.fb_ptr();
    this.fbW = this.wasm.fb_width();
    this.fbH = this.wasm.fb_height();
    this.canvas.width = this.fbW;
    this.canvas.height = this.fbH;
    this.imageData = this.ctx.createImageData(this.fbW, this.fbH);
  }

  write(str) {
    const bytes = typeof str === "string" ? this.encoder.encode(str) : str;
    new Uint8Array(this.mem.buffer, this.scratchPtr, bytes.length).set(bytes);
    this.wasm.tx_write(this.scratchPtr, bytes.length);

    if (this.liveRegion) {
      const text = (typeof str === "string" ? str : this.decoder.decode(bytes))
        .replace(/\x1b\[[0-9;?]*[A-Za-z]/g, "")
        .replace(/[\x00-\x09\x0b-\x1f\x7f]/g, "");
      if (text.trim().length > 0) {
        this.liveRegion.textContent = text;
        if (this.ttsEnabled && "speechSynthesis" in window) {
          const utter = new SpeechSynthesisUtterance(text);
          window.speechSynthesis.speak(utter);
        }
      }
    }
  }

  resize(cols, rows) {
    this.wasm.resize(cols, rows);
    this._syncCanvasSize();
    this.flushFrame();
  }

  fitToViewport(maxCols = 80, maxRows = 24) {
    const cols = Math.max(20, Math.min(maxCols, Math.floor((window.innerWidth - 32) / 12)));
    const rows = Math.max(8, Math.min(maxRows, Math.floor((window.innerHeight - 96) / 20)));
    this.resize(cols, rows);
    return { cols, rows };
  }

  setScrollbackLimit(lines) {
    this.wasm.set_scrollback_limit(lines);
    this.flushFrame();
  }

  setTts(enabled) {
    this.ttsEnabled = enabled;
    if (!enabled && "speechSynthesis" in window) {
      window.speechSynthesis.cancel();
    }
  }

  flushFrame() {
    this.wasm.render();
    const pixels = new Uint8ClampedArray(this.mem.buffer, this.fbPtr, this.fbW * this.fbH * 4);
    this.imageData.data.set(pixels);
    this.ctx.putImageData(this.imageData, 0, 0);
    if (this.wasm.take_bel()) {
      this.canvas.style.borderColor = "#f5ca6e";
      setTimeout(() => (this.canvas.style.borderColor = "#2a2f3a"), 150);
    }
  }

  canvasToCell(e) {
    const rect = this.canvas.getBoundingClientRect();
    const x = Math.max(0, Math.min(rect.width - 1, e.clientX - rect.left));
    const y = Math.max(0, Math.min(rect.height - 1, e.clientY - rect.top));
    const col = Math.floor((x / rect.width) * (this.fbW / 12));
    const row = Math.floor((y / rect.height) * (this.fbH / 20));
    return { col, row };
  }

  _copyRangeToClipboard(c0, r0, c1, r1) {
    const outLen = this.wasm.copy_range(c0, r0, c1, r1, this.scratchPtr, 4096);
    if (outLen > 0) {
      const bytes = new Uint8Array(this.mem.buffer, this.scratchPtr, outLen);
      const text = this.decoder.decode(bytes);
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).catch(() => {});
      }
    }
  }

  _drainRx() {
    let out = "";
    while (true) {
      const b = this.wasm.rx_pop();
      if (b < 0) break;
      if (b === 13 || b === 10) {
        if (out.length > 0) {
          this.write(out);
          out = "";
        }
        const cmd = this.lineBuf;
        this.lineBuf = "";
        if (this.onCommand) this.onCommand(cmd);
      } else if (b >= 32 && b < 127) {
        const ch = String.fromCharCode(b);
        this.lineBuf += ch;
        out += ch;
      }
    }
    if (out.length > 0) this.write(out);
    this.flushFrame();
  }

  _bindEvents() {
    this.canvas.addEventListener(
      "wheel",
      (e) => {
        e.preventDefault();
        this.wasm.scroll_view(e.deltaY < 0 ? 3 : -3);
        this.flushFrame();
      },
      { passive: false }
    );

    this.canvas.addEventListener("mousedown", (e) => {
      const { col, row } = this.canvasToCell(e);
      if (this.wasm.is_mouse_reporting()) {
        this.wasm.mouse_event(e.button, col, row, 1);
        this._drainRx();
        return;
      }
      if (e.metaKey || e.ctrlKey) {
        const cols = this.fbW / 12;
        const outLen = this.wasm.copy_range(0, row, cols - 1, row, this.scratchPtr, 4096);
        if (outLen > 0) {
          const line = this.decoder.decode(new Uint8Array(this.mem.buffer, this.scratchPtr, outLen));
          const urlRegex = /https?:\/\/[^\s"'<>]+/g;
          let m;
          while ((m = urlRegex.exec(line)) !== null) {
            if (col >= m.index && col < m.index + m[0].length) {
              window.open(m[0], "_blank", "noopener");
              return;
            }
          }
        }
      }
      if (e.detail === 3) {
        const cols = this.fbW / 12;
        this.wasm.set_selection(0, row, cols - 1, row);
        this._copyRangeToClipboard(0, row, cols - 1, row);
        this.flushFrame();
        return;
      }
      this.selStart = { col, row };
      this.selEnd = { col, row };
      this.wasm.clear_selection();
      this.flushFrame();
      this.isDragging = true;
    });

    this.canvas.addEventListener("dblclick", (e) => {
      const { col, row } = this.canvasToCell(e);
      const cols = this.fbW / 12;
      const outLen = this.wasm.copy_range(0, row, cols - 1, row, this.scratchPtr, 4096);
      if (outLen <= 0) return;
      const line = this.decoder.decode(new Uint8Array(this.mem.buffer, this.scratchPtr, outLen));
      if (col >= line.length || /\s/.test(line[col])) return;
      let start = col;
      let end = col;
      while (start > 0 && !/\s/.test(line[start - 1])) start--;
      while (end + 1 < line.length && !/\s/.test(line[end + 1])) end++;
      this.wasm.set_selection(start, row, end, row);
      this._copyRangeToClipboard(start, row, end, row);
      this.flushFrame();
    });

    window.addEventListener("mousemove", (e) => {
      if (!this.isDragging) return;
      this.selEnd = this.canvasToCell(e);
      if (this.selStart && this.selEnd) {
        this.wasm.set_selection(
          this.selStart.col,
          this.selStart.row,
          this.selEnd.col,
          this.selEnd.row
        );
      }
      this.flushFrame();
    });

    window.addEventListener("mouseup", (e) => {
      if (this.wasm.is_mouse_reporting()) {
        const { col, row } = this.canvasToCell(e);
        this.wasm.mouse_event(e.button, col, row, 0);
        this._drainRx();
        return;
      }
      if (!this.isDragging) return;
      this.isDragging = false;
      if (
        this.selStart &&
        this.selEnd &&
        (this.selStart.col !== this.selEnd.col || this.selStart.row !== this.selEnd.row)
      ) {
        this._copyRangeToClipboard(
          this.selStart.col,
          this.selStart.row,
          this.selEnd.col,
          this.selEnd.row
        );
      }
    });

    window.addEventListener("paste", (e) => {
      const text = (e.clipboardData || window.clipboardData).getData("text");
      if (!text) return;
      e.preventDefault();
      const bytes = this.encoder.encode(text.slice(0, 200));
      new Uint8Array(this.mem.buffer, this.scratchPtr, bytes.length).set(bytes);
      this.wasm.paste_bytes(this.scratchPtr, bytes.length);
      this._drainRx();
    });

    window.addEventListener("keydown", (e) => {
      if (e.metaKey || e.altKey) return;
      // Leave keys alone for focused page controls and INDEX overlays.
      const active = document.activeElement;
      if (
        active &&
        active !== this.canvas &&
        active !== document.body &&
        active !== document.documentElement
      ) {
        return;
      }
      e.preventDefault();
      this.wasm.clear_selection();

      if (e.shiftKey && e.key === "PageUp") {
        this.wasm.scroll_view(12);
        this.flushFrame();
        return;
      }
      if (e.shiftKey && e.key === "PageDown") {
        this.wasm.scroll_view(-12);
        this.flushFrame();
        return;
      }
      if (e.shiftKey && e.key === "ArrowUp") {
        this.wasm.scroll_view(1);
        this.flushFrame();
        return;
      }
      if (e.shiftKey && e.key === "ArrowDown") {
        this.wasm.scroll_view(-1);
        this.flushFrame();
        return;
      }

      this.wasm.scroll_to_bottom();

      if (e.key === "Enter") {
        const cmd = this.lineBuf;
        this.lineBuf = "";
        if (this.onCommand) this.onCommand(cmd);
      } else if (e.key === "Backspace") {
        if (this.lineBuf.length > 0) {
          this.lineBuf = this.lineBuf.slice(0, -1);
          this.write("\x08 \x08");
        }
      } else if (e.key.length === 1 && !e.ctrlKey) {
        this.lineBuf += e.key;
        this.write(e.key);
      }
      this.flushFrame();
    });
  }
}

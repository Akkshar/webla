# webla

A logic analyser that runs in the browser. Plug a cheap FX2-based analyser
(the 8-channel "24 MHz" Saleae Logic clones) into a computer or Android
phone, open the page in Chrome or Edge, capture, and decode UART, I²C and
SPI. There is nothing to install and nothing leaves the tab.

- **Rust core compiled to WebAssembly** (`core/`), with no wasm-bindgen
  and no dependencies. It holds the samples, keeps a summary pyramid
  (OR/AND per block) so the view and the decoders can skip idle stretches,
  and does all decoding.
- **WebUSB driver for fx2lafw** (`web/src/fx2lafw.js`), written from the
  protocol: it loads sigrok's open firmware into the FX2's RAM through the
  chip's boot-ROM request, then streams samples from bulk endpoint 2.
- **Plain ES modules** for the UI (`web/`), with no build step besides the
  WASM.
- **VCD in and out**, compatible with sigrok-cli and PulseView.
- **Edge trigger**: arm on a rising, falling or either edge of any channel;
  the capture keeps 10 % from before the edge and marks it with cursor A.
- **Works offline** once loaded (service worker), and installs as an app.

**Try it:** https://akkshar.github.io/webla/ (add `?demo` to open the demo
capture). Write-up: [Why a browser can't stream a ₹500 logic analyser above
6 MHz on Windows](docs/windows-6mhz-ceiling.md).

## Status

| Part | State |
|---|---|
| Core: storage, summary, UART/I²C/SPI decoders, VCD | done, 19 unit tests |
| UI: waveform view, zoom/pan, cursors, decoder panels, results list, demo capture | done, checked in Chromium |
| WebUSB driver | 6 tests against a fake device (`node --test tools/driver.test.mjs`) |
| Edge trigger | 4 unit tests (`tools/trigger.test.mjs`); checked in the page with a simulated analyser (trigger point at cursor A, stop while waiting) |
| Offline | checked: page and demo load with the server stopped |
| Real analyser (Windows 11, node-usb) | firmware upload + re-enumeration work (fx2lafw 1.4); **6 MHz streams cleanly** (30 M samples in 5.004 s); 8 MHz stopped after 2.2 s, 12-24 MHz within the first transfers |
| Real analyser in Chrome (Windows 11) | connect + firmware upload + capture work; same ceiling as node-usb: 12 MHz stopped after 2 reads, 24 MHz after 1 |

### Sample-rate ceiling on Windows

The FX2 has a 2 KB FIFO and stops streaming for good once it overflows
(sigrok reports this as "Device only sent N samples"). At 24 MHz that is
85 µs of slack. WinUSB in its default mode leaves gaps between queued
reads, so on Windows the clean ceiling measured so far is 6 MHz even with
30 reads (300 ms) queued. Chrome behaves the same (tested), and one huge
read is worse: the overflow happens inside it and nothing comes back, so
the gaps are inside WinUSB, not between JavaScript calls. WinUSB's RAW_IO
mode removes them, but neither Chrome nor node-usb turns it on. On Windows
the page therefore marks rates above 6 MHz and says so when a capture
stops early. Linux, macOS and Android queue reads without gaps (not yet
measured here).

## Run it

```powershell
./build.ps1 -Firmware      # WASM -> web/core.wasm; firmware from a local sigrok install
node tools/serve.mjs       # http://localhost:5181/  (add ?demo to open the demo)
```

Needs Rust with the `wasm32-unknown-unknown` target and Node 18+.
`cargo test --release --manifest-path core/Cargo.toml` runs the core tests.

## Using an analyser

1. Windows only: install the WinUSB driver for the analyser once with
   [Zadig](https://zadig.akeo.ie/). If PulseView already works, it is there.
2. Press **Connect analyser** and pick the device. The first time after
   plugging in, webla loads the fx2lafw firmware and the analyser restarts
   as a new USB device; Chrome may ask you to pick it again.
3. Choose a rate and a length and press **Capture**.

The analyser's case says CH1–CH8; webla, like sigrok, numbers them D0–D7.
Every row shows both labels.

## Firmware

The FX2 has no flash, so it needs firmware on every power-up. webla uses
sigrok's [fx2lafw](https://sigrok.org/wiki/Fx2lafw) (GPL-2.0-or-later),
loaded at runtime from `web/firmware/`, or from a `.fw` file the user picks.
`build.ps1 -Firmware` copies it from a local sigrok install. The firmware
images are not committed to this repository. Hosting them publicly needs
their licence and a source offer alongside.

## Layout

```
core/            Rust crate -> core.wasm (cdylib) and native tests (rlib)
  capture.rs     samples + OR/AND summary pyramid, range and edge search
  uart.rs i2c.rs spi.rs   decoders -> 16-byte annotations
  vcd.rs         import/export
  demo.rs        synthetic signal builder (demo capture + test ground truth)
web/             the page
  src/core.js    C-ABI wrapper
  src/fx2lafw.js WebUSB driver
  src/scope.js   canvas waveform view
  src/app.js     UI wiring
tools/serve.mjs  zero-dependency dev server
```

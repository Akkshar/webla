# webla

A logic analyser that runs in the browser. Plug a cheap FX2-based analyser
(the 8-channel "24 MHz" Saleae Logic clones) into a computer or Android
phone, open the page in Chrome or Edge, capture, and decode UART, I²C, SPI,
1-Wire, WS2812 and CAN. There is nothing to install and nothing leaves the
tab.

![webla decoding UART text and an I²C transaction from the serial-bus demo](docs/img/demo-serial.png)

**Decoders** (all in Rust, each tested against signals generated in `core/src/demo.rs`):

| Protocol | What it shows |
|---|---|
| UART | bytes and text, parity and framing errors, baud-rate guess from the shortest pulses |
| I²C | start/stop/repeated start, 7-bit address with R/W, data, ACK/NAK |
| SPI | MOSI/MISO words for all four modes, LSB/MSB first, 8-32 bit words, CS framing |
| 1-Wire | reset, presence (or its absence), ROM and DS18B20 function commands by name, the scratchpad temperature in °C, CRC-8 check |
| WS2812 | every LED's colour, drawn in that colour, per latched frame, stray bits flagged |
| CAN 2.0A/B | standard and 29-bit IDs, RTR, DLC, data, CRC-15 check, ACK; bit de-stuffing with stuff-error detection; the bit clock re-synchronises on edges like a real controller (tested with a 1 % fast sender) |

**Measure**: frequency, duty cycle, period and pulse-width ranges and edge
counts for every channel, over the visible range or between cursors A and B.
Clicking a channel snaps the cursor to the nearest edge.

**Share a capture as a link**: the whole capture (as a change list,
deflated), its decoders and the view travel in the URL fragment, which
browsers never send to a server. The 320,000-sample sensors demo is a
1.4 KB link.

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

**Try it:** https://akkshar.github.io/webla/ ·
[serial-bus demo](https://akkshar.github.io/webla/?demo) ·
[sensors and LEDs demo](https://akkshar.github.io/webla/?demo=sensors). Write-up: [Why a browser can't stream a ₹500 logic analyser above
6 MHz on Windows](docs/windows-6mhz-ceiling.md).

![The sensors demo: a DS18B20 conversation on 1-Wire decoded down to its scratchpad bytes, with WS2812 and CAN below](docs/img/demo-sensors.png)

## Status

| Part | State |
|---|---|
| Core: storage, summary, six decoders, measurements, VCD, share encoding | done, 37 unit tests |
| UI: waveform view, zoom/pan, edge-snapping cursors, decoder panels, measure panel, results list, two demo captures, share links | done, checked in Chromium (including a share-link round trip) |
| WebUSB driver | 6 tests against a fake device (`node --test tools/driver.test.mjs`) |
| Edge trigger | 4 unit tests (`tools/trigger.test.mjs`); checked in the page with a simulated analyser (trigger point at cursor A, stop while waiting) |
| Offline | checked: page and demo load with the server stopped |
| Real analyser (Windows 11, node-usb) | firmware upload + re-enumeration work (fx2lafw 1.4); **6 MHz streams cleanly** (30 M samples in 5.004 s); 8 MHz stopped after 2.2 s, 12-24 MHz within the first transfers |
| Timing against a known signal | an Arduino Mega 2560's Timer1 toggling D22 every 1 ms (500 Hz from a 16 MHz ceramic resonator): 1,984 edges in 2 s at 4 MHz, mean period 2,016.22 µs (495.98 Hz). The resonator runs 0.81 % slow, in line with the 0.8 % measured for this board earlier |
| Real analyser in Chrome (Windows 11) | connect + firmware upload + capture work; same ceiling as node-usb: 12 MHz stopped after 2 reads, 24 MHz after 1 |
| Real analyser (Ubuntu 24.04, Linux 6.8, node-usb) | same laptop, USB port, analyser and driver code as the Windows rows: firmware upload + re-enumeration work; 4, 8 and 12 MHz complete (5 s each); **24 MHz streams cleanly**: 100 M samples (4.167 s) in 4.176 s, three runs out of three. Chrome on Linux not tested yet |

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
stops early. On Linux the same driver code (through node-usb), on the same
laptop, USB port and analyser, streams 24 MHz cleanly, so the ceiling is
in WinUSB, not in the analyser, the laptop or the JavaScript. Chrome on
Linux, macOS and Android are not measured yet.

## Run it

```powershell
./build.ps1 -Firmware      # WASM -> web/core.wasm; firmware from a local sigrok install
node tools/serve.mjs       # http://localhost:5181/  (add ?demo to open the demo)
```

Needs Rust with the `wasm32-unknown-unknown` target and Node 18+.
`cargo test --release --manifest-path core/Cargo.toml` runs the core tests.

### Previewing a PR

CI builds the page for every pull request and keeps it for 14 days. To try
a PR without Rust:

```sh
node tools/preview.mjs 27   # http://localhost:5182/  (add ?demo)
```

It needs the [GitHub CLI](https://cli.github.com/) (`gh`), signed in. It
downloads the artifact of the latest successful CI run for the PR's head
commit into a temporary folder and prints the commit it serves.

## Using an analyser

1. Windows: install the WinUSB driver for the analyser once with
   [Zadig](https://zadig.akeo.ie/). If PulseView already works, it is there.
   Linux: run `sh tools/linux-setup.sh` once. It adds a udev rule so your
   user (not only root) may open the analyser, installs sigrok's firmware
   and copies it to `~/webla-firmware/` for the file picker, and connects
   the Chromium snap's `raw-usb` interface if you use that.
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
tools/serve.mjs  zero-dependency dev server (shared code: tools/server.mjs)
tools/preview.mjs  serve a PR's CI build (see Previewing a PR)
```

# webla UI: the next round

This is the plan for the next round of work on the web UI. It sets the direction, the order of the work and the reasons, and it lists the tickets that carry the work out. It was written from the code on `main` as of 2026-12-17 (`web/`, `core/src/`, the README and CI).

Nothing in it is built yet. The first UI ticket is a static mockup, which the owner reviews. No other UI work starts until that mockup merges.

## Who it is for

- **People with an analyser.** Hobbyists, embedded developers and students who own a cheap FX2 clone (8 channels, "24 MHz") and want to capture and decode without installing PulseView. Many are part-way through debugging a circuit, so the page has to be quick to read, never wrong about units or channel numbers, and clear about why a capture failed.
- **People without one.** Visitors who try the demos (`?demo`, `?demo=sensors`), open a VCD file or follow a share link. For them the page has to work at once, explain what it is by showing it, and make the path to a real capture obvious without nagging.

## What the code does today, and what is missing

The page works: capture, trigger, six decoders, measurements, VCD in and out, share links and offline use. Reading the code for this plan turned up the following gaps. Each one is covered by a ticket below.

**Security and robustness**

| Where | What | Ticket |
|---|---|---|
| `web/index.html:14-19` | Fonts come from Google's servers. That breaks the planned CSP (`style-src 'self'` and no `font-src`), it means the README's "nothing leaves the tab" isn't quite true (every visit tells Google about it), and the fonts are missing offline on a first visit. | U2 |
| `web/sw.js:47` | The service worker also caches responses from `fonts.googleapis.com` and `fonts.gstatic.com`, and any same-origin GET, not only the app shell. | C5 |
| `web/src/scope.js:156`, `web/src/app.js:407`, `:414`, `:771` | `innerHTML` and `insertAdjacentHTML` templates. None of them carries untrusted text today, but they block Trusted Types, and `app.js:414` writes a `style=` attribute, which `style-src 'self'` blocks. Setting styles through the CSSOM (`el.style.x = …`, `style.setProperty`) is allowed by the CSP and can stay. | U2 |
| `web/src/app.js:80-91` with `:636-652` | **Use-after-free.** Loading a demo, a VCD file or a share link (including a `hashchange`) while a capture is streaming frees the capture that the stream is still writing into. The next `append` then writes through a dangling pointer into WASM memory. | C2 (the bridge refuses), U3 (the UI prevents it) |
| `web/src/app.js:500` | A share link is inflated with no limit on the output, so a small link can expand to hundreds of megabytes before the core sees it. | C3 |
| `core/src/share.rs:61` | A link may describe up to 256 Mi samples, so about 20 bytes of link can make the page allocate 256 MB. | C1 |
| `core/src/vcd.rs:11`, `:161-183` | A VCD import may create 1 Gi samples. The value-change and timestamp lists have no cap, nothing limits line length or the number of `$var`s, and the page reads a file of any size into memory first (`app.js:104`). | C1, C3 |
| `core/src/lib.rs:173-290` | Channels, word sizes and the sample point are clamped, but `baud`, `bitrate` and the capture's `samplerate` reach the decoders unchecked. Zero, a negative number, `NaN` or `Infinity` all get through, and a share link can set any of them. | C2 |
| `web/src/app.js:503-507` | Decoder settings from a share link are spread over the defaults without checking them. | C3, U4 |
| `web/src/app.js:549`, `web/src/fx2lafw.js:123` | The firmware picker accepts `.fw` only through the `accept` attribute, with no size limit and no `.ihx` support. | C4 |
| `web/src/app.js:627` | Capture turns into Stop on the same button, and Connect, the demo menu and Open VCD stay active during a capture. | U3 |
| `.github/workflows/ci.yml:18,25,42` | Actions are pinned by tag (`@v4`), not by commit. | C6 |

**Design and usability**

- The empty state is a 38 px headline ("Read the wires.") above a paragraph and a bullet list of platform notes. It reads more like a landing page than an instrument, and the notes (browser, Windows driver) appear before anyone needs them.
- Decoded results show one decoder at a time, at most 2,000 rows, sorted again on every refresh, with no search, filter or export.
- Nothing shows where the visible window sits in a long capture.
- Cursors show A, B, Δt and 1/Δt in a line of text. There is no edge count between them unless you look at the Measure panel.
- Keyboard: arrows, `+`/`-`, `0` and Esc work once the waveform has focus. There is no edge-to-edge or annotation-to-annotation movement and no list of shortcuts. On touch screens one finger pans; there is no pinch zoom.
- Two wire colours are too faint against the page for a graphical object (WCAG 1.4.11 asks for 3:1). Orange `#e07a1f` has 2.9:1 on `#fbfcfb` and 2.5:1 on `#e8ecea`; yellow `#c9a400` has 2.3:1 and 2.0:1. Green `#2f9a55` is exactly 3.0:1 on `#e8ecea`.
- Numbers in the UI font (Atkinson Hyperlegible) aren't set in tabular figures, so columns of values jitter. Numbers in Martian Mono are already fixed-width.

**What needs no new core work.** The overview strip can use `Capture.columns(0, length / width, width)`, which already reads the summary pyramid. Next/previous edge can use `Capture.find`, edges between cursors can use `Capture.measure`, and the decoded table can use the `Anns` arrays as they are. The core and bridge tickets in this round are all about limits and checks.

## Direction

Treat the page as an instrument: a bench scope's screen, PulseView, a timing diagram in a datasheet. The waveforms are the page; everything else is a labelled control or a readout.

**Keep:**

- the light "datasheet" palette (`--paper`, `--panel`, `--ink`, the solder-mask green `--mask` for cursors and primary actions);
- resistor-colour-code channels;
- on every lane, the D-number and the CH pill printed on the analyser's case;
- Martian Mono for every number, Atkinson Hyperlegible Next for words, both now served from `web/fonts/`.

**Layout** (the mockup settles the details):

```
┌ bar: webla │ Source: Connect · Demo ▾ · Open VCD │ Rate · Samples · = span · Trigger │ Capture  Stop │ Copy link · Save VCD ┐
│ status line: source label · rate · samples · duration · state / error, with at most one action button                   │
├ overview strip (whole capture, visible window boxed) ──────────────────────────────────────┬ Decoders ────────────────┤
│ ruler                                                                                      │  cards: mapping, params  │
│ cursor bar: A 1.204 ms   B 1.311 ms   Δt 107.0 µs   1/Δt 9.346 kHz   D3: 12 edges         │  inline validation       │
│ D0 CH1 ▌ UART TX   ───┐_┌──┐__┌─                                                          ├ Measure ─────────────────┤
│ D1 CH2 ▌ I²C SCL   ...                                                                     │  per channel, tabular    │
│ decoder lanes                                                                              │                          │
├ Decoded (bottom drawer, resizable): Time │ Decoder │ Field │ Value   [filter ▾] [search] [CSV] ─────────────────────────┤
```

- **Decoded data moves to a bottom drawer.** A table with time, decoder, field and value needs width. The side panel keeps the things you set (decoders) and the things you read per channel (Measure). The drawer collapses to one line.
- **The status line is the single place for state and errors.** It shows where the capture came from ("Demo: serial buses", "Capture", "from a link: …", a file name), its rate, length and duration, and what is happening ("Waiting for a rising edge on D3 (CH4)… 4.2 s"). It shows at most one action button. Errors are in `--err` with a plain cause and a next step.
- **Narrow screens and tablets.** Below about 900 px the side panel stacks under the waveforms, and the bar wraps into two rows (source and acquisition). Touch targets are at least 40 px.

**Look and motion rules** (from the ticket, applied):

- Hairline rules, flat panels, corners of 3 px or less, no shadows (the inset selection stripe on decoder cards stays), no gradients, no glass, no glow, no icons standing in for words, no emoji.
- Motion only where it carries data: the waveform filling in during a capture, the progress percentage, the trigger's waiting time. Nothing fades, slides or counts up. `goTo` jumps; it doesn't scroll smoothly. With `prefers-reduced-motion: reduce`, the live redraw during a capture drops to about 4 per second, and nothing else changes because nothing else moves.
- Copy is plain and specific: sentence case, units on every number, no marketing words. Errors say what happened, why if known, and what to do.

**Numbers:**

- Times in engineering units: ns, µs, ms, s, with a space before the unit, from `fmtTime`.
- Rates in Hz, kHz, MHz.
- `font-variant-numeric: tabular-nums` on every number set in the UI font.
- A column of values uses one unit and one precision, so the digits line up (the Measure table, the decoded table's time column).

**Wire colours.** The hues stay, because they match the clip wires. Orange and yellow get a 1 px darker outline on the trace (or a darker shade of the same hue) to reach 3:1, and the mockup shows which. Colour is never the only cue: every lane carries its D-number and CH pill.

## Ideas weighed

| Idea | Verdict | Why |
|---|---|---|
| First run without a device: demo first, clear path to Connect | **Keep** (U5) | A visitor learns what the page does fastest by seeing a decoded capture. A first visit with no hash, no `?demo` and no analyser already permitted (`navigator.usb.getDevices()` empty or no WebUSB) opens the serial-bus demo, labelled "Demo: serial buses (synthetic signals)" in the status line. The bar keeps Connect as the primary button. A returning user with a permitted analyser gets the empty instrument with "Analyser found: press Connect", not the demo. The big headline and the notes list go away. |
| Platform limits explained where they matter | **Keep** (U5) | Each note appears at the point where it applies. No WebUSB: Connect is disabled and a one-line reason sits next to it. Windows: rates above 6 MHz say "stops early on Windows" in the menu, as now, plus the advice when a capture stops early. Zadig: only in the error when the device can't be opened on Windows. udev: only in that error on Linux. |
| Decoded data as a table linked to the waveform, filter, search, CSV | **Keep** (U7) | This is the biggest gain in usefulness. It covers all decoders in one time-ordered table, filters by decoder and by errors only, and searches by text. Clicking a row jumps to it; with Enter on a focused row too. A row count shows "n of m". The list is virtualised (fixed row height, only visible rows in the DOM), so 100 k rows stay smooth and the 2,000-row limit goes. CSV export puts a `'` before cells that start with `=`, `+`, `-`, `@`, Tab or CR, because decoded UART text from a shared capture could otherwise run as a spreadsheet formula. |
| Overview strip from the summary pyramid | **Keep** (U6) | It is cheap: one `columns()` call per capture, cached, and redrawn as a capture fills in. It shows where you are in a 100 M-sample capture, and you can click or drag it to move the view. |
| Cursor measurements next to the cursors | **Keep, small** (U6) | Δt and 1/Δt exist already. The cursor bar adds the edge count between A and B on the lane where a cursor was last placed, and sets the numbers in tabular figures. The Measure panel keeps the per-channel table. |
| Keyboard: zoom, pan, next/previous edge or annotation, shortcuts sheet | **Keep** (U8) | Bench-scope users expect it. Proposed keys: ←/→ pan (Shift: a screen); `+`/`-` zoom; `0` fit; ↑/↓ choose a lane; `[`/`]` previous/next edge on that lane; `,`/`.` previous/next annotation of the selected decoder; `a`/`b` put cursor A/B at the view's centre; Esc clears cursors; `?` opens the sheet (a `<dialog>`). |
| Pinch and pan on tablets | **Keep, later** (U9) | Android Chrome has WebUSB, and a tablet on the bench is a real use. Two pointers pinch-zoom around their midpoint, one pans, and a tap places cursor A. An A/B toggle in the cursor bar replaces Shift-click. `touch-action: none` applies on the lanes only, so the page still scrolls. It comes after the keyboard work because fewer people use it. |
| Decoder setup with mapping, parameters and validation | **Keep** (U10) | Wrong mappings are the most common reason a decode shows nothing. Channel pickers show the D-number, CH pill and name, and a channel used twice in one decoder is flagged. Numeric fields show the allowed range and refuse values outside it inline. The bridge checks them again (C2). |
| Every state designed | **Keep** (U5, with the copy below) | Errors are where a hobbyist gives up. The mockup draws each one, and U5 builds them. |
| Accessibility: contrast, focus order, text alternatives | **Keep** (U11) | The decoded table is the text alternative for decoder lanes. Each lane label gets an accessible name ("D3, CH4, SPI MOSI, 128 edges in view"). Focus order follows the layout. Visible focus rings use the `--mask` colour. It also covers the contrast fixes above. It comes last because it audits the finished layout. |
| Dark theme, protocol-level triggers, more decoders, multiple captures in tabs, decoding in a Worker | **Out of scope this round** | None of them is in the ticket's list or needed for the goals above. A Worker for VCD import becomes a ticket only if C1's limits still leave a parse that blocks the tab for more than about 2 s. |

### Every state, with the planned copy

| State | Where | Planned text (or close to it) |
|---|---|---|
| No WebUSB (Firefox, Safari) | beside Connect, disabled | "This browser can't reach USB devices. Demos and VCD files still work. Use Chrome or Edge to capture." |
| Chooser closed, nothing picked | (silent) | — |
| Permission denied / device busy | status, error | "The browser could not open the analyser. Close PulseView or sigrok-cli if either is running." plus the OS line (Zadig on Windows, `tools/linux-setup.sh` on Linux) |
| Firmware file missing | status + "Choose firmware file" | "The analyser needs fx2lafw-saleae-logic.fw from sigrok-firmware-fx2lafw. Choose the file; it stays in this tab." |
| Firmware file rejected | status, error | "That file isn't fx2lafw firmware (expected a .fw or .ihx file up to 16 KB)." |
| Firmware loaded, permission not carried over | status + Connect | "Firmware loaded. The analyser restarted as a new USB device: press Connect and pick it again." |
| Firmware version wrong | status, error | "fx2lafw 2.x is not supported (need 1.x)." |
| Waiting for trigger | status, live | "Waiting for a rising edge on D3 (CH4)… 4.2 s" + Stop |
| Capturing | status, live | "Capturing at 4 MHz… 37 %" + Stop; Capture disabled |
| Stopped by the user | status | "Stopped after 1.2 s (4.8 M of 10 M samples)." |
| Unplugged mid-capture | status, error | "The analyser was unplugged after 3.1 M samples. Showing what arrived." |
| Stopped early, Windows, above 6 MHz | status, error | "The analyser stopped sending after 2.2 M samples. On Windows it streams reliably only up to 6 MHz; pick that or lower." + link to the write-up |
| Stopped early, elsewhere | status, error | "… Try a lower sample rate, a USB port on the computer itself rather than a hub, or another cable." |
| Not enough memory | status, error | "Not enough memory for 100 M samples. Pick a shorter capture." |
| VCD parse error | status, error | "Could not open trace.vcd: bad timestamp '#12a' (line 40)." |
| VCD too big | status, error | "trace.vcd is 210 MB; webla opens VCD files up to 64 MB." |
| Link too big or corrupt | status, error | "This link's capture is larger than webla accepts (more than 128 M samples)." / "This link is damaged (truncated at byte 1,204)." |
| Opened from a link | status | "from a link: Demo: serial buses · 4 MHz · 320,000 samples · 80 ms". No capture starts and no USB call happens. |
| Copy link too long | status, error | "This capture needs a 2.1 MB link, too long to share. Use Save VCD instead." |

## Security plan

Each requirement from the ticket, what the code does now, and the ticket that closes the gap.

1. **CSP meta tag, first in `<head>`.** Not met. U2 adds the tag, removes the `innerHTML` templates and the `style=` attribute, and self-hosts the two fonts (both are under the SIL Open Font License; the licence file goes next to them). C8 adds a test that keeps it that way.
   - **The policy needs one addition, `font-src 'self'`.** With `default-src 'none'` and no `font-src`, the browser blocks every web font, including self-hosted ones. The alternative is to drop the web fonts and use system fonts. The plan assumes the addition; the owner decides in the PR review.
   - **Trusted Types fit**, with `require-trusted-types-for 'script'; trusted-types webla`. Once the `innerHTML` templates are gone, the only sink left is `navigator.serviceWorker.register('sw.js')`. U2 checks whether Chromium treats it as a sink; if it does, one policy named `webla` returns only the fixed `sw.js` URL. Browsers without Trusted Types ignore the directive.
   - A meta CSP can't set `frame-ancestors`, so the page can still be framed. Nothing on the page acts without a click inside it, and USB permission prompts name the real origin, so this is noted, not fixed.
2. **Untrusted text rendered as text only.** Met today: channel names, sources and decoded values go through `textContent`. C8's test fails on any `innerHTML`, `outerHTML`, `insertAdjacentHTML` or `document.write` in `web/`. CSV export guards against formulas (U7).
3. **Limits on untrusted input, checked in the core.** Partly met: both formats have a sample cap, but at 256 Mi and 1 Gi. C1 sets these limits in `core/src/` (the values are proposals; the owner can change them in review):

   | Limit | Value | Why |
   |---|---|---|
   | Samples from a VCD or a link | 128 Mi (134,217,728) | Above the page's largest capture (100 M), so every webla capture round-trips. 128 MB is survivable on a phone. |
   | VCD file size | 64 MiB, checked by the bridge before reading the file (C3) and again by the core | Big enough for long sigrok exports. C1 measures how long a 64 MiB file takes to parse and reports it in the PR. |
   | VCD line length | 64 KiB | Real files have short lines; this rejects a single endless line. |
   | `$var` declarations | 1,024 (the first 8 one-bit wires are used) | Bounds the header without refusing files from bigger tools. |
   | Value changes | 16 Mi | Bounds the event list (16 bytes each, 256 MB at most). |
   | Channel names | 64 characters each, cut on import | Display only. |
   | Inflated share link | 16 MiB, enforced while inflating (C3) | The deflate stream is read in chunks, and reading stops past the cap. |
   | Share link fragment | 2 MiB of text | Above `MAX_LINK` (1.5 MB) for links webla makes. |
   | Share-link metadata (`m=`) | 16 KiB of JSON | Names, source, decoders and the view are small. |

   Every failure returns an error message with a position where there is one ("line 40", "byte 1,204"), never a panic. A Rust panic in WASM traps and leaves the core unusable, so C1 also removes the `assert!` in `wl_capture_commit` in favour of a checked path, and C1's tests include fuzz-style cases (truncations, huge varints, endless lines).
4. **A share link only loads.** Met today, and kept: `openLink` never calls USB. U3 makes the label "from a link" and makes a `hashchange` during a capture wait until the capture ends. U4 opens the link through C3's checked entry point.
5. **Settings are integers in range, checked by the core or the bridge.** Not met for `baud`, `bitrate` and `samplerate`. C2 defines the ranges, checks them in Rust (out-of-range settings return null plus an error text instead of decoding) and again in `core.js`, which throws a `RangeError` with a readable message:

   | Setting | Range |
   |---|---|
   | Capture sample rate | one of `RATES` in `fx2lafw.js` (the bridge); any finite rate from 1 Hz to 1 GHz in the core |
   | Capture length | integer, 1 to 128 Mi |
   | Pre-trigger samples | integer, 0 to the capture length |
   | Channel | integer 0–7; 255 = not connected where a decoder allows it |
   | UART | baud an integer from 50 to 20,000,000; data bits 5–9; parity 0–2; stop bits 1–2 |
   | SPI | mode 0–3; word bits 1–32; bit order and CS polarity are booleans |
   | I²C | SCL and SDA different channels |
   | CAN | bit rate an integer from 10,000 to 1,000,000; sample point 0.5–0.9 (a ratio, so the one non-integer) |
   | View from a link | start finite; samples per pixel finite and > 0 |

6. **One capture at a time, started only by a click.** Partly met. U3 disables Capture during a capture and adds a separate Stop. It also disables Connect, the demo menu, Open VCD and decoder changes that would free the capture, and defers `hashchange`. Every capture starts from the Capture button's click handler. C2 makes the bridge refuse to write into a freed capture (the methods throw), so the use-after-free above can't happen even through a UI bug.
7. **WebUSB.** `requestDevice` already filters only 0925:3881 and 1d50:608c and runs only from the Connect click. C4 adds a test that pins the filter list. It also adds `parseFirmware(name, bytes)` to `fx2lafw.js`: it accepts a `.fw` (raw image) or `.ihx` (Intel HEX, checksums checked) file only, caps the file at 64 KiB and the image at 16 KiB (the FX2's RAM), and rejects anything else with a clear message. The firmware never leaves the browser: it is read with `File.arrayBuffer()` and sent only to the device. U3's file picker uses `accept=".fw,.ihx"`.
8. **The service worker caches only same-origin GETs of the app shell.** Not met. C5 limits the cache to an explicit list (the shell files plus `fonts/*.woff2`). It drops the Google Fonts rule, ignores other origins, `firmware/` and any other path, and bumps the cache name so old entries go.
9. **CI actions pinned to commit SHAs.** Not met. C6 pins `actions/checkout`, `actions/upload-pages-artifact` and `actions/deploy-pages` to full SHAs with the tag in a comment. `.github/` is protected, so the owner merges it.

## Owner previews

`core.wasm` is built by CI and not committed, so a branch can't be opened by URL. The options:

| Option | How | Cost |
|---|---|---|
| **A. Fall back to the published `core.wasm`** | When `core.wasm` is missing, `core.js` loads `https://akkshar.github.io/webla/core.wasm`. The branch's `web/` still has to be served from somewhere: locally, or through a third-party raw-file proxy. | It widens `connect-src` to another origin, against requirement 1. The published core can differ from the branch's `core.js` ABI, so any branch that changes the core breaks in confusing ways. It still gives no URL without a third-party proxy. **Not recommended.** |
| **B. Per-PR preview on Pages** | CI deploys `main` at `/webla/` and every open PR at `/webla/pr/<n>/` from a `gh-pages` branch. | The PR workflow needs `contents: write`. That is acceptable for same-repo agent branches but has to be refused for forks. Every preview is public. The live site's service worker (scope `/webla/`) also controls the previews. Its cache is network-first and path-keyed, so it doesn't mix files up, but a preview must not register its own worker. Moving from the Pages artifact deploy to a branch deploy is about 80 lines of workflow plus a clean-up job for closed PRs. It gives a real HTTPS URL, which matters for testing WebUSB on an Android tablet. |
| **C. PR artifact plus a local script** (recommended first) | CI uploads the built `web/` (with `core.wasm`) as an artifact on every PR run. `node tools/preview.mjs <pr>` downloads it with `gh run download` into a fresh temporary folder and serves it at `http://localhost:5182/`. | About 10 lines of workflow and about 80 of script. It needs no write permission and nothing public, and it works offline once downloaded. The owner needs `gh` and Node, which the repo already needs. There is no URL for a phone, but `localhost` on the desktop is enough to check layout, and hardware tests already happen on the owner's machine. |

C7 builds option C. If the owner wants phone previews later, option B is a follow-up ticket. C7 changes `.github/`, so the owner merges it.

## Phases and tickets

Every ticket below is blocked by this plan's ticket (#3), so nothing starts until the owner merges the plan. Within each agent the tickets form a chain, so two PRs from the same agent never edit the same files at once. Each ticket is sized for a PR of about 400 lines or fewer. Tickets that change what the owner sees carry `review:owner`, because the owner asked to see UI work before it merges. Tickets that touch `.github/` go to the owner anyway, as a protected path. No ticket needs `model:opus`: the design choices are made here and in the mockup.

**Phase 0: mockup and hardening (in parallel).** The mockup gates all other UI work. The Claude tickets don't touch UI files.

| Key | Issue | Owner | Title | Blocked by | Labels |
|---|---|---|---|---|---|
| U1 | #4 | Antigravity | Static mockup of the direction | #3 | review:owner |
| C1 | #5 | Claude | Core: hard limits for VCD import and share links | #3 | |
| C2 | #6 | Claude | Core and bridge: settings ranges, freed-capture guard | C1 (#5) | |
| C3 | #7 | Claude | Bridge: checked entry points for VCD files and share links | C2 (#6) | |
| C4 | #8 | Claude | Driver: firmware file checks (.fw/.ihx, size caps), pinned USB filters | #3 | review:owner |
| C5 | #9 | Claude | Service worker: cache only the app shell | #3 | |
| C6 | #10 | Claude | CI: pin actions to SHAs, run every `tools/*.test.mjs` | #3 | (protected) |
| C7 | #11 | Claude | Owner previews: PR artifact and `tools/preview.mjs` | C6 (#10) | (protected) |

**Phase 1: security in the UI**, after U1 merges.

| Key | Issue | Owner | Title | Blocked by | Labels |
|---|---|---|---|---|---|
| U2 | #12 | Antigravity | CSP meta tag, Trusted Types, self-hosted fonts, no HTML templates | U1 (#4), C5 (#9) | |
| C8 | #13 | Claude | Test: CSP and no-HTML-sink guard | U2 (#12), C6 (#10) | |
| U3 | #14 | Antigravity | One capture at a time: Stop button, locked controls, "from a link" | U2 (#12), C2 (#6), C4 (#8) | review:owner |
| U4 | #15 | Antigravity | Open VCD files and share links through the checked bridge | U3 (#14), C3 (#7) | |

**Phase 2: the new layout and the main features.**

| Key | Issue | Owner | Title | Blocked by | Labels |
|---|---|---|---|---|---|
| U5 | #16 | Antigravity | Layout to the mockup, first run, every state | U4 (#15), C7 (#11) | review:owner |
| U7 | #17 | Antigravity | Decoded data table: all decoders, filter, search, jump, CSV | U5 (#16) | review:owner |
| U6 | #18 | Antigravity | Overview strip and cursor bar | U7 (#17) | review:owner |
| U10 | #19 | Antigravity | Decoder setup: mapping, parameters, inline validation | U6 (#18) | review:owner |

**Phase 3: input and accessibility.**

| Key | Issue | Owner | Title | Blocked by | Labels |
|---|---|---|---|---|---|
| U8 | #20 | Antigravity | Keyboard navigation and shortcuts sheet | U10 (#19) | review:owner |
| U9 | #21 | Antigravity | Touch: pinch zoom, pan, tap cursors | U8 (#20) | review:owner |
| U11 | #22 | Antigravity | Accessibility pass: contrast, focus order, text alternatives | U9 (#21) | review:owner |

The order inside phase 2 puts the decoded table first because it is the largest gain for people with real captures. The overview strip and cursor bar come next because they change the waveform header, which the table doesn't touch.

### The bridge contract after C2 and C3

These are additions to the exports of `web/src/core.js`, which is the contract between the two agents. Antigravity's tickets U3, U4 and U10 depend on them.

```js
export const LIMITS;              // { samples, vcdBytes, linkChars, linkInflated, metaBytes, nameChars }
export const DECODERS;            // { uart: {defaults, ranges}, i2c: …, spi: …, onewire: …, ws2812: …, can: … }
export function checkDecoder(type, cfg);        // -> normalised cfg, or throws RangeError('UART baud must be 50–20,000,000')
export function checkCaptureSettings({ samplerate, samples, pre });  // -> same, or throws RangeError

Core#importVcdFile(file)          // Promise<{capture, names}>; checks file.size before reading
Core#readShareLink(hash)          // Promise<null | {capture, names, source, decoders, view}>; caps the inflated size
Core#makeShareLink(capture, { names, source, decoders, view }, base)   // Promise<string>; throws if too long
Capture#decode*(cfg)              // runs checkDecoder first; throws on a freed capture
Capture#append(bytes)             // throws on a freed capture instead of writing through a null pointer
```

`DEFAULTS` and `NAMES` move from `app.js` into `DECODERS`, so the UI and the share-link reader agree on the known decoder types. The pure checks live in a new `web/src/checks.js`, owned by Claude, re-exported by `core.js` and tested with `node --test` without WASM. `sw.js` adds it to the shell list.

### What the mockup must show (U1)

The mockup is static HTML and CSS in `docs/mockup/`, which U1 gives to Antigravity, plus screenshots in the PR. It uses no scripts and no `style=` attributes, so it already holds under the CSP, and it draws waveforms as inline SVG or CSS, not screenshots of the current page. It shows:

1. the main screen with the serial-bus demo loaded: bar, status line, overview strip, ruler, cursor bar, eight lanes with D-number and CH pills, three decoder lanes, the side panel and the decoded drawer;
2. first run without a device, and the same with WebUSB missing;
3. a capture running (Capture disabled, Stop, percentage) and waiting for a trigger;
4. the error states from the table above, at least: device busy, firmware file needed, stopped early on Windows, VCD parse error and link corrupt;
5. decoder setup with one validation error showing;
6. the shortcuts sheet;
7. a tablet width (about 800 px) and a phone width (about 400 px);
8. the orange and yellow wire fix next to the current colours, with their contrast ratios.

The owner decides on the mockup. Its look then binds U5 to U11.

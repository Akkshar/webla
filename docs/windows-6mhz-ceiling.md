# Why a browser can't stream a ₹500 logic analyser above 6 MHz on Windows

*2026-12-03 · [webla](https://akkshar.github.io/webla/)*

webla is a logic analyser that runs in a web page. Plug in one of the cheap
8-channel "24 MHz" analysers (a Cypress FX2 chip on a small board, sold as a
Saleae Logic clone for about ₹500), open the page in Chrome or Edge, press
Capture, and it decodes UART, I²C and SPI. The USB driver is about 200 lines
of JavaScript using WebUSB; the decoders are Rust compiled to WebAssembly.

The box says 24 MHz. On my Windows 11 laptop the most it streams reliably is
6 MHz. Here is what I measured and why.

## How these analysers stream

The FX2 has no sample memory. It runs sigrok's open-source fx2lafw firmware,
which samples the eight inputs into a small FIFO and ships each full 512-byte
packet to the host over USB 2.0 bulk transfers. The host must keep reading
continuously. The FIFO holds 2 KB, which at 24 MHz (24 MB/s) is about
85 microseconds of data. If the host stops reading for longer than that, the
FIFO overflows and the firmware stops sending for good. sigrok reports this as
"Device only sent N samples"; webla says "The analyser stopped sending after N
samples."

So the requirement is not average throughput (USB 2.0 manages 24 MB/s
easily). The host must never pause for more than 85 µs at 24 MHz, 170 µs at
12 MHz, or about 340 µs at 6 MHz.

## What I measured

webla queues 30 reads of about 10 ms of data each (300 ms of buffering), the
same scheme libsigrok uses, and sends the START command only once the reads are
queued. I captured with the page's own driver code from Node through
[node-usb](https://github.com/node-usb/node-usb)'s WebUSB implementation, then
repeated the high rates in Chrome by hand.

| Rate | Node (node-usb, libusb 1.0.30) | Chrome on Windows 11 |
|---|---|---|
| 4 MHz | 8 M samples, complete, 2.002 s | – |
| 6 MHz | 30 M samples, complete, 5.004 s | – |
| 8 MHz | stopped after 2.2 s | – |
| 12 MHz | stopped after 1–19 reads | stopped after 2 reads (240,640 samples) |
| 24 MHz | stopped after the first read | stopped after the first read (240,128 samples) |

Firmware upload, re-enumeration and capture all worked in both. The failures
land exactly on read boundaries: 240,128 bytes is one 10 ms read at 24 MHz.

## Why

It is not JavaScript being slow. With 300 ms of reads queued, a garbage
collection pause or a slow frame can't drain the queue. The reads are already
waiting in the USB stack.

The gap is inside Windows' WinUSB driver. In its default mode WinUSB hands
queued reads to the host controller one at a time, with a short pause between
them, and at 12 MHz and above that pause is longer than the FIFO's slack. To
check, I tried the opposite of queueing: a single read covering the whole
capture (12 MB at 24 MHz), so there are no boundaries between reads. It came
back with nothing. WinUSB splits large reads internally, the overflow happened
inside the read, and the read never completed. The pauses are in the driver,
not in my code.

WinUSB has a RAW_IO mode that passes reads straight to the controller without
the pauses. libusb 1.0.30 can switch it on, but neither node-usb nor Chrome
does.

## What webla does about it

On Windows the Rate menu marks 8 MHz and up as "stops early on Windows", the
page defaults to 4 MHz, and when a capture stops early the message says to use
6 MHz or lower instead of blaming the cable. The partial capture is kept and
shown.

## Linux: 24 MHz streams

*Added 2026-12-07.* I booted the same laptop into Ubuntu 24.04 (Linux 6.8)
and ran the same driver code through node-usb, with the analyser in the same
USB port. Every capture completed:

| Rate | Samples | Signal | Took |
|---|---|---|---|
| 4 MHz | 20 M | 5.000 s | 5.008 s |
| 8 MHz | 40 M | 5.000 s | 5.006 s |
| 12 MHz | 60 M | 5.000 s | 5.006 s |
| 24 MHz | 24 M | 1.000 s | 1.003 s |
| 24 MHz | 100 M, three runs | 4.167 s | 4.175 to 4.176 s |

The analyser, the laptop, the USB port, the driver code and node-usb were the
same as on Windows; only the operating system's USB stack changed. So the
6 MHz ceiling is in WinUSB, as the single-read test suggested, and not in the
analyser, the laptop's USB controller or the JavaScript.

## What I haven't measured yet

Chrome on Linux: it talks to the kernel's USB interface directly rather than
through libusb, so I expect the same result, but I haven't run it. macOS, and
Chrome on Android with a USB-OTG cable, which is the interesting case: a phone
becomes a logic analyser.

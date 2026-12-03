//! webla core: everything the browser page does with sample data.
//!
//! Exposed to JavaScript through a plain C ABI (no wasm-bindgen): objects
//! are raw pointers into WASM memory, numbers are numbers. Sample indexes
//! that can exceed 2^31 are returned as `f64` so JavaScript never sees a
//! negative i32.

pub mod ann;
pub mod capture;
pub mod demo;
pub mod i2c;
pub mod spi;
pub mod uart;
pub mod vcd;

use ann::Ann;
use capture::Capture;
use std::cell::RefCell;

thread_local! {
    /// Text side channel: channel names after an import, or the last error.
    static TEXT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn set_text(s: &str) {
    TEXT.with(|t| *t.borrow_mut() = s.as_bytes().to_vec());
}

fn boxed<T>(v: T) -> *mut T {
    Box::into_raw(Box::new(v))
}

/// # Safety
/// `p` must come from this module's matching constructor and still be live.
unsafe fn r<'a, T>(p: *const T) -> &'a T {
    unsafe { &*p }
}

// ---- memory ---------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn wl_alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len);
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `ptr`/`len` must be a pair returned by `wl_alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        unsafe { drop(Vec::from_raw_parts(ptr, 0, len)) }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wl_text_ptr() -> *const u8 {
    TEXT.with(|t| t.borrow().as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn wl_text_len() -> usize {
    TEXT.with(|t| t.borrow().len())
}

// ---- captures -------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn wl_capture_new(samplerate: f64, capacity: usize) -> *mut Capture {
    boxed(Capture::with_capacity(capacity, samplerate))
}

/// # Safety
/// `c` must be a live capture pointer; it is invalid afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_capture_free(c: *mut Capture) {
    if !c.is_null() {
        unsafe { drop(Box::from_raw(c)) }
    }
}

/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_capture_len(c: *const Capture) -> f64 {
    unsafe { r(c) }.len() as f64
}

/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_capture_samplerate(c: *const Capture) -> f64 {
    unsafe { r(c) }.samplerate
}

/// # Safety
/// `c` must be a live capture pointer. The pointer is invalidated by any
/// call that may grow the capture or WASM memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_capture_data(c: *const Capture) -> *const u8 {
    unsafe { r(c) }.samples.as_ptr()
}

/// Make room for `n` more samples and return where JavaScript should write
/// them. Follow with `wl_capture_commit`.
///
/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_capture_reserve(c: *mut Capture, n: usize) -> *mut u8 {
    let cap = unsafe { &mut *c };
    cap.samples.reserve(n);
    let len = cap.samples.len();
    unsafe { cap.samples.as_mut_ptr().add(len) }
}

/// Mark `n` samples written after `wl_capture_reserve` as valid.
///
/// # Safety
/// `c` must be a live capture pointer and `n` no more than was reserved
/// and actually written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_capture_commit(c: *mut Capture, n: usize) {
    let cap = unsafe { &mut *c };
    let len = cap.samples.len();
    assert!(len + n <= cap.samples.capacity());
    unsafe { cap.samples.set_len(len + n) };
    cap.update_summary();
}

/// # Safety
/// `c` live; `out` must point to `2 * ncols` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_capture_columns(c: *const Capture, start: f64, spp: f64, ncols: u32, out: *mut u8) {
    let out = unsafe { std::slice::from_raw_parts_mut(out, 2 * ncols as usize) };
    unsafe { r(c) }.columns(start, spp, out);
}

/// Next (or previous) sample whose masked value differs from `value`;
/// -1 when there is none.
///
/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_capture_find(c: *const Capture, mask: u8, value: u8, from: f64, forward: u32) -> f64 {
    let cap = unsafe { r(c) };
    let from = from.max(0.0) as usize;
    let hit = if forward != 0 {
        cap.find_change(mask, value, from)
    } else {
        cap.find_change_rev(mask, value, from)
    };
    hit.map_or(-1.0, |i| i as f64)
}

// ---- decoders -------------------------------------------------------------

/// Channel numbers of 8 or more (JavaScript passes 255) mean "not connected".
fn opt(ch: u8) -> Option<u8> {
    (ch < 8).then_some(ch)
}

/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_decode_uart(
    c: *const Capture,
    ch: u8,
    baud: f64,
    data_bits: u8,
    parity: u8,
    stop_bits: u8,
    invert: u32,
) -> *mut Vec<Ann> {
    let cfg = uart::UartCfg {
        ch: ch.min(7),
        baud,
        data_bits,
        parity: match parity {
            1 => uart::Parity::Odd,
            2 => uart::Parity::Even,
            _ => uart::Parity::None,
        },
        stop_bits,
        invert: invert != 0,
    };
    boxed(uart::decode(unsafe { r(c) }, &cfg))
}

/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_uart_guess_baud(c: *const Capture, ch: u8) -> f64 {
    uart::guess_baud(unsafe { r(c) }, ch.min(7))
}

/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_decode_i2c(c: *const Capture, scl: u8, sda: u8) -> *mut Vec<Ann> {
    boxed(i2c::decode(unsafe { r(c) }, scl.min(7), sda.min(7)))
}

/// `mode` is the SPI mode 0..=3; channel 255 means "not connected".
///
/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn wl_decode_spi(
    c: *const Capture,
    clk: u8,
    mosi: u8,
    miso: u8,
    cs: u8,
    mode: u8,
    msb_first: u32,
    bits: u8,
    cs_active_high: u32,
) -> *mut Vec<Ann> {
    let cfg = spi::SpiCfg {
        clk: clk.min(7),
        mosi: opt(mosi),
        miso: opt(miso),
        cs: opt(cs),
        cpol: mode & 2 != 0,
        cpha: mode & 1 != 0,
        msb_first: msb_first != 0,
        bits,
        cs_active_high: cs_active_high != 0,
    };
    boxed(spi::decode(unsafe { r(c) }, &cfg))
}

/// # Safety
/// `v` must come from a `wl_decode_*` call and still be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_anns_ptr(v: *const Vec<Ann>) -> *const Ann {
    unsafe { r(v) }.as_ptr()
}

/// # Safety
/// `v` must come from a `wl_decode_*` call and still be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_anns_len(v: *const Vec<Ann>) -> usize {
    unsafe { r(v) }.len()
}

/// # Safety
/// `v` must come from a `wl_decode_*` call; it is invalid afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_anns_free(v: *mut Vec<Ann>) {
    if !v.is_null() {
        unsafe { drop(Box::from_raw(v)) }
    }
}

// ---- demo and files -------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn wl_demo() -> *mut Capture {
    boxed(demo::demo_capture())
}

/// Parse a VCD file from `len` bytes at `ptr`. Returns null on error (the
/// message is in the text buffer); on success the text buffer holds the
/// channel names, one per line.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_vcd_import(ptr: *const u8, len: usize) -> *mut Capture {
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    let Ok(text) = std::str::from_utf8(bytes) else {
        set_text("file is not UTF-8 text");
        return std::ptr::null_mut();
    };
    match vcd::import(text) {
        Ok(imp) => {
            set_text(&imp.names.join("\n"));
            boxed(imp.capture)
        }
        Err(e) => {
            set_text(&e);
            std::ptr::null_mut()
        }
    }
}

/// Write the capture as VCD into the text buffer; returns its length.
///
/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_vcd_export(c: *const Capture, nch: u8) -> usize {
    let s = vcd::export(unsafe { r(c) }, nch);
    set_text(&s);
    s.len()
}

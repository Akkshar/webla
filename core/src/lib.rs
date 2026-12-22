//! webla core: everything the browser page does with sample data.
//!
//! Exposed to JavaScript through a plain C ABI (no wasm-bindgen): objects
//! are raw pointers into WASM memory, numbers are numbers. Sample indexes
//! that can exceed 2^31 are returned as `f64` so JavaScript never sees a
//! negative i32.

pub mod ann;
pub mod can;
pub mod capture;
pub mod demo;
pub mod i2c;
pub mod limits;
pub mod measure;
pub mod onewire;
pub mod share;
pub mod spi;
pub mod uart;
pub mod vcd;
pub mod ws2812;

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
    if !(samplerate.is_finite() && (limits::MIN_SAMPLERATE..=limits::MAX_SAMPLERATE).contains(&samplerate)) {
        set_text("sample rate must be between 1 Hz and 1 GHz");
        return std::ptr::null_mut();
    }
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

/// Mark `n` samples written after `wl_capture_reserve` as valid. Returns 1
/// on success; 0 (message in the text buffer, capture unchanged) when `n`
/// is more than the reserved room.
///
/// # Safety
/// `c` must be a live capture pointer and the `n` samples must have been
/// written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_capture_commit(c: *mut Capture, n: usize) -> u32 {
    let cap = unsafe { &mut *c };
    let len = cap.samples.len();
    match len.checked_add(n) {
        Some(end) if end <= cap.samples.capacity() => {
            unsafe { cap.samples.set_len(end) };
            cap.update_summary();
            1
        }
        _ => {
            set_text("more samples committed than were reserved");
            0
        }
    }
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

/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_decode_onewire(c: *const Capture, ch: u8) -> *mut Vec<Ann> {
    boxed(onewire::decode(unsafe { r(c) }, ch.min(7)))
}

/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_decode_ws2812(c: *const Capture, ch: u8) -> *mut Vec<Ann> {
    boxed(ws2812::decode(unsafe { r(c) }, ch.min(7)))
}

/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_decode_can(c: *const Capture, ch: u8, bitrate: f64, sample_point: f64, invert: u32) -> *mut Vec<Ann> {
    let cfg = can::CanCfg {
        ch: ch.min(7),
        bitrate,
        sample_point,
        invert: invert != 0,
    };
    boxed(can::decode(unsafe { r(c) }, &cfg))
}

// ---- measurements -----------------------------------------------------------

/// Write the 11 fields of `measure::Stats` (in `to_array` order) to `out`.
///
/// # Safety
/// `c` live; `out` must point to 11 writable f64s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_measure(c: *const Capture, ch: u8, start: f64, end: f64, out: *mut f64) {
    let s = measure::measure(unsafe { r(c) }, ch.min(7), start.max(0.0) as usize, end.max(0.0) as usize);
    unsafe { std::slice::from_raw_parts_mut(out, 11) }.copy_from_slice(&s.to_array());
}

/// Nearest edge on `ch` within `radius` samples of `at`; -1 if none.
///
/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_nearest_edge(c: *const Capture, ch: u8, at: f64, radius: f64) -> f64 {
    measure::nearest_edge(unsafe { r(c) }, ch.min(7), at.max(0.0) as usize, radius.max(0.0) as usize).map_or(-1.0, |e| e as f64)
}

// ---- demo and files -------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn wl_demo() -> *mut Capture {
    boxed(demo::demo_capture())
}

#[unsafe(no_mangle)]
pub extern "C" fn wl_demo_sensors() -> *mut Capture {
    boxed(demo::demo_sensors())
}

/// Encode the capture for a share link into the text buffer (raw bytes,
/// not UTF-8); returns the length.
///
/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_share_encode(c: *const Capture, nch: u8) -> usize {
    let bytes = share::encode(unsafe { r(c) }, nch);
    let n = bytes.len();
    TEXT.with(|t| *t.borrow_mut() = bytes);
    n
}

/// Decode a share-link payload; null on error (message in the text buffer).
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_share_decode(ptr: *const u8, len: usize) -> *mut Capture {
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    match share::decode(bytes) {
        Ok(c) => boxed(c),
        Err(e) => {
            set_text(&e);
            std::ptr::null_mut()
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn text() -> String {
        TEXT.with(|t| String::from_utf8(t.borrow().clone()).unwrap())
    }

    #[test]
    fn capture_new_checks_the_rate() {
        for ok in [1.0, 24e6, 1e9] {
            set_text("");
            let c = wl_capture_new(ok, 16);
            assert!(!c.is_null(), "{ok}");
            assert_eq!(text(), "");
            unsafe { wl_capture_free(c) };
        }
        for bad in [0.5, 0.0, -1.0, 1e9 + 1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            set_text("");
            assert!(wl_capture_new(bad, 16).is_null(), "{bad}");
            assert!(text().contains("1 Hz and 1 GHz"), "{bad}");
        }
    }

    #[test]
    fn capture_commit_is_checked() {
        let c = wl_capture_new(1e6, 0);
        unsafe {
            let p = wl_capture_reserve(c, 8);
            std::ptr::write_bytes(p, 5, 4);
            assert_eq!(wl_capture_commit(c, 4), 1);
            assert_eq!(wl_capture_len(c), 4.0);

            // More than the reserved room: refused, length unchanged.
            set_text("");
            let room = (*c).samples.capacity() - 4;
            assert_eq!(wl_capture_commit(c, room + 1), 0);
            assert_eq!(wl_capture_len(c), 4.0);
            assert!(text().contains("more samples committed"));

            // Overflow of len + n.
            set_text("");
            assert_eq!(wl_capture_commit(c, usize::MAX), 0);
            assert_eq!(wl_capture_len(c), 4.0);
            assert!(!text().is_empty());
            wl_capture_free(c);
        }
    }
}

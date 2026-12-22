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

/// Channel 255 (JavaScript's "not connected") is `None`; 0..=7 is a channel.
/// Anything else is out of range.
fn opt(ch: u8) -> Result<Option<u8>, String> {
    match ch {
        0..=7 => Ok(Some(ch)),
        255 => Ok(None),
        _ => Err("channel must be 0 to 7, or 255 for not connected".into()),
    }
}

fn chan(ch: u8) -> Result<u8, String> {
    if ch < 8 { Ok(ch) } else { Err("channel must be 0 to 7".into()) }
}

fn in_range(v: f64, lo: f64, hi: f64, what: &str) -> Result<f64, String> {
    if v.is_finite() && v.fract() == 0.0 && (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(format!("{what} must be a whole number from {} to {}", limits::commas(lo as u64), limits::commas(hi as u64)))
    }
}

/// Box the decoder output, or null with the error in the text buffer.
fn decoded(r: Result<Vec<Ann>, String>) -> *mut Vec<Ann> {
    match r {
        Ok(v) => boxed(v),
        Err(e) => {
            set_text(&e);
            std::ptr::null_mut()
        }
    }
}

/// # Safety
/// `c` must be a live capture pointer. Returns null (message in the text
/// buffer) when a setting is out of range.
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
    let cfg = (|| {
        Ok(uart::UartCfg {
            ch: chan(ch)?,
            baud: in_range(baud, limits::MIN_BAUD, limits::MAX_BAUD, "baud rate")?,
            data_bits: in_range(data_bits.into(), 5.0, 9.0, "data bits")? as u8,
            parity: match parity {
                0 => uart::Parity::None,
                1 => uart::Parity::Odd,
                2 => uart::Parity::Even,
                _ => return Err("parity must be 0, 1 or 2".to_string()),
            },
            stop_bits: in_range(stop_bits.into(), 1.0, 2.0, "stop bits")? as u8,
            invert: invert != 0,
        })
    })();
    decoded(cfg.map(|cfg| uart::decode(unsafe { r(c) }, &cfg)))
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
    let chans = chan(scl).and_then(|scl| chan(sda).map(|sda| (scl, sda)));
    decoded(chans.and_then(|(scl, sda)| {
        if scl == sda {
            return Err("SCL and SDA must be different channels".to_string());
        }
        Ok(i2c::decode(unsafe { r(c) }, scl, sda))
    }))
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
    let cfg = (|| {
        Ok(spi::SpiCfg {
            clk: chan(clk)?,
            mosi: opt(mosi)?,
            miso: opt(miso)?,
            cs: opt(cs)?,
            cpol: in_range(mode.into(), 0.0, 3.0, "mode")? as u8 & 2 != 0,
            cpha: mode & 1 != 0,
            msb_first: msb_first != 0,
            bits: in_range(bits.into(), 1.0, 32.0, "word bits")? as u8,
            cs_active_high: cs_active_high != 0,
        })
    })();
    decoded(cfg.map(|cfg| spi::decode(unsafe { r(c) }, &cfg)))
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
    decoded(chan(ch).map(|ch| onewire::decode(unsafe { r(c) }, ch)))
}

/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_decode_ws2812(c: *const Capture, ch: u8) -> *mut Vec<Ann> {
    decoded(chan(ch).map(|ch| ws2812::decode(unsafe { r(c) }, ch)))
}

/// # Safety
/// `c` must be a live capture pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wl_decode_can(c: *const Capture, ch: u8, bitrate: f64, sample_point: f64, invert: u32) -> *mut Vec<Ann> {
    let cfg = (|| {
        if !(0.5..=0.9).contains(&sample_point) {
            return Err("sample point must be from 0.5 to 0.9".to_string());
        }
        Ok(can::CanCfg {
            ch: chan(ch)?,
            bitrate: in_range(bitrate, limits::MIN_CAN_BITRATE, limits::MAX_CAN_BITRATE, "bit rate")?,
            sample_point,
            invert: invert != 0,
        })
    })();
    decoded(cfg.map(|cfg| can::decode(unsafe { r(c) }, &cfg)))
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

    /// Null with `msg` in the text buffer, or a live result that is freed.
    fn check(v: *mut Vec<Ann>, ok: bool, what: &str) {
        if ok {
            assert!(!v.is_null(), "{what} should decode");
            unsafe { wl_anns_free(v) };
        } else {
            assert!(v.is_null(), "{what} should be refused");
            assert!(!text().is_empty(), "{what} should leave a message");
        }
    }

    #[test]
    fn decoder_ranges() {
        let c = wl_capture_new(1e6, 16);
        unsafe {
            let uart = |ch, baud, db, par, sb| wl_decode_uart(c, ch, baud, db, par, sb, 0);
            for (ch, baud, db, par, sb, ok) in [
                (0, 50.0, 5, 0, 1, true),
                (7, 20e6, 9, 2, 2, true),
                (8, 9600.0, 8, 0, 1, false),
                (0, 49.0, 8, 0, 1, false),
                (0, 20e6 + 1.0, 8, 0, 1, false),
                (0, 9600.5, 8, 0, 1, false),
                (0, 0.0, 8, 0, 1, false),
                (0, -9600.0, 8, 0, 1, false),
                (0, f64::NAN, 8, 0, 1, false),
                (0, f64::INFINITY, 8, 0, 1, false),
                (0, 9600.0, 4, 0, 1, false),
                (0, 9600.0, 10, 0, 1, false),
                (0, 9600.0, 8, 3, 1, false),
                (0, 9600.0, 8, 0, 0, false),
                (0, 9600.0, 8, 0, 3, false),
            ] {
                set_text("");
                check(uart(ch, baud, db, par, sb), ok, &format!("uart {ch} {baud} {db} {par} {sb}"));
            }

            for (scl, sda, ok) in [(0, 7, true), (7, 0, true), (0, 8, false), (8, 0, false), (3, 3, false), (255, 0, false)] {
                set_text("");
                check(wl_decode_i2c(c, scl, sda), ok, &format!("i2c {scl} {sda}"));
            }

            for (clk, mosi, mode, bits, ok) in [
                (0, 255, 0, 1, true),
                (7, 7, 3, 32, true),
                (8, 1, 0, 8, false),
                (0, 8, 0, 8, false),
                (0, 1, 4, 8, false),
                (0, 1, 0, 0, false),
                (0, 1, 0, 33, false),
            ] {
                set_text("");
                check(wl_decode_spi(c, clk, mosi, 255, 255, mode, 1, bits, 0), ok, &format!("spi {clk} {mosi} {mode} {bits}"));
            }

            for (ch, ok) in [(0, true), (7, true), (8, false), (255, false)] {
                set_text("");
                check(wl_decode_onewire(c, ch), ok, &format!("onewire {ch}"));
                set_text("");
                check(wl_decode_ws2812(c, ch), ok, &format!("ws2812 {ch}"));
            }

            for (ch, rate, sp, ok) in [
                (0, 10e3, 0.5, true),
                (7, 1e6, 0.9, true),
                (8, 500e3, 0.75, false),
                (0, 9999.0, 0.75, false),
                (0, 1e6 + 1.0, 0.75, false),
                (0, 500e3, 0.49, false),
                (0, 500e3, 0.91, false),
                (0, 500e3, f64::NAN, false),
                (0, f64::NAN, 0.75, false),
            ] {
                set_text("");
                check(wl_decode_can(c, ch, rate, sp, 0), ok, &format!("can {ch} {rate} {sp}"));
            }
            wl_capture_free(c);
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

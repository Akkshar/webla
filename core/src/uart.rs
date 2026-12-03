//! Asynchronous serial (UART) decoder.

use crate::ann::{self, Ann};
use crate::capture::Capture;

#[derive(Clone, Copy, Debug)]
pub enum Parity {
    None,
    Odd,
    Even,
}

#[derive(Clone, Copy, Debug)]
pub struct UartCfg {
    pub ch: u8,
    pub baud: f64,
    /// 5..=9
    pub data_bits: u8,
    pub parity: Parity,
    /// 1 or 2
    pub stop_bits: u8,
    /// Idle-low line (e.g. RS-232 levels seen before the transceiver).
    pub invert: bool,
}

impl UartCfg {
    pub fn new(ch: u8, baud: f64) -> Self {
        UartCfg {
            ch,
            baud,
            data_bits: 8,
            parity: Parity::None,
            stop_bits: 1,
            invert: false,
        }
    }
}

/// Decode every frame on the channel. Rows: 0 data, 1 errors.
pub fn decode(cap: &Capture, cfg: &UartCfg) -> Vec<Ann> {
    let mut out = Vec::new();
    let bit = cap.samplerate / cfg.baud;
    if !(bit >= 2.0) || cap.is_empty() {
        return out; // under two samples per bit cannot be decoded
    }
    let mask = 1u8 << cfg.ch;
    let idle = if cfg.invert { 0 } else { mask };
    let busy = idle ^ mask;
    let mark = |i: usize| (cap.samples[i] & mask != 0) != cfg.invert;
    let db = cfg.data_bits.clamp(5, 9) as usize;
    let pb = usize::from(!matches!(cfg.parity, Parity::None));
    let sb = cfg.stop_bits.clamp(1, 2) as usize;
    let frame = 1 + db + pb + sb;
    let n = cap.len();

    // Only trust a start bit after the line has been seen idle.
    let Some(mut pos) = cap.find_change(mask, busy, 0) else {
        return out;
    };
    while let Some(s) = cap.find_change(mask, idle, pos) {
        let at = |k: f64| (s as f64 + k * bit) as usize;
        if s as f64 + frame as f64 * bit > n as f64 {
            break;
        }
        if mark(at(0.5)) {
            // Glitch shorter than half a bit: not a start bit.
            match cap.find_change(mask, busy, s) {
                Some(p) => pos = p,
                None => break,
            }
            continue;
        }
        let mut v = 0u32;
        let mut ones = 0;
        for i in 0..db {
            if mark(at(1.5 + i as f64)) {
                v |= 1 << i;
                ones += 1;
            }
        }
        let data_start = at(1.0);
        let data_end = at(1.0 + db as f64);
        out.push(Ann::new(data_start, data_end, ann::UART_DATA, v, 0));
        if pb == 1 {
            let p = mark(at(1.5 + db as f64));
            let total = ones + usize::from(p);
            let ok = match cfg.parity {
                Parity::Odd => total % 2 == 1,
                Parity::Even => total % 2 == 0,
                Parity::None => true,
            };
            if !ok {
                out.push(Ann::new(data_end, at(2.0 + db as f64), ann::UART_PARITY_ERR, v, 1));
            }
        }
        let first_stop = 1 + db + pb;
        let stop_ok = (0..sb).all(|j| mark(at(first_stop as f64 + 0.5 + j as f64)));
        let last_stop_mid = at(frame as f64 - 0.5);
        if stop_ok {
            pos = last_stop_mid;
        } else {
            let kind = if v == 0 { ann::UART_BREAK } else { ann::UART_FRAME_ERR };
            out.push(Ann::new(at(first_stop as f64), at(frame as f64), kind, v, 1));
            // Wait for the line to return to idle before hunting the next start bit.
            match cap.find_change(mask, busy, last_stop_mid) {
                Some(p) => pos = p,
                None => break,
            }
        }
    }
    out
}

const STANDARD: &[f64] = &[
    300.0, 600.0, 1200.0, 2400.0, 4800.0, 9600.0, 14400.0, 19200.0, 28800.0, 31250.0, 38400.0,
    57600.0, 74880.0, 76800.0, 115200.0, 128000.0, 230400.0, 250000.0, 256000.0, 460800.0,
    500000.0, 921600.0, 1e6, 1.5e6, 2e6, 3e6,
];

/// Guess the baud rate from the shortest pulses seen on the channel.
/// Returns 0 when there are too few edges to tell.
pub fn guess_baud(cap: &Capture, ch: u8) -> f64 {
    let mask = 1u8 << ch;
    let mut widths = Vec::new();
    let Some(mut prev) = cap.find_change(mask, cap.samples.first().copied().unwrap_or(0), 0) else {
        return 0.0;
    };
    while widths.len() < 4000 {
        let Some(next) = cap.find_change(mask, cap.samples[prev], prev) else {
            break;
        };
        let w = next - prev;
        if w >= 2 {
            widths.push(w);
        }
        prev = next;
    }
    if widths.len() < 8 {
        return 0.0;
    }
    let min = *widths.iter().min().unwrap() as f64;
    // Average the pulses that look like single bits to smooth ±1 sample jitter.
    let singles: Vec<f64> = widths
        .iter()
        .map(|&w| w as f64)
        .filter(|&w| w < min * 1.5)
        .collect();
    let width = singles.iter().sum::<f64>() / singles.len() as f64;
    let est = cap.samplerate / width;
    STANDARD
        .iter()
        .copied()
        .find(|s| (est - s).abs() / s < 0.08)
        .unwrap_or(est.round())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::Tracks;

    fn line(sr: f64, baud: f64, bytes: &[u8], cfg_parity: Parity, stop: u8) -> Capture {
        let mut t = Tracks::new(sr);
        t.set_initial(0, true);
        let mut at = 100e-6;
        for &b in bytes {
            at = t.uart_byte(0, at, baud, b, cfg_parity, stop);
            at += 3.0 / baud;
        }
        t.render(at + 100e-6)
    }

    #[test]
    fn decodes_bytes_8n1() {
        let msg = b"Hi\x00\xFF\x55";
        let cap = line(1e6, 115200.0, msg, Parity::None, 1);
        let anns = decode(&cap, &UartCfg::new(0, 115200.0));
        let vals: Vec<u8> = anns.iter().filter(|a| a.kind == ann::UART_DATA).map(|a| a.value as u8).collect();
        assert_eq!(vals, msg);
        assert!(anns.iter().all(|a| a.kind == ann::UART_DATA));
    }

    #[test]
    fn checks_parity() {
        let cap = line(2e6, 9600.0, &[0x41, 0x43], Parity::Even, 1);
        let mut cfg = UartCfg::new(0, 9600.0);
        cfg.parity = Parity::Even;
        let anns = decode(&cap, &cfg);
        assert_eq!(anns.len(), 2, "{anns:?}");
        cfg.parity = Parity::Odd;
        let anns = decode(&cap, &cfg);
        assert_eq!(anns.iter().filter(|a| a.kind == ann::UART_PARITY_ERR).count(), 2);
    }

    #[test]
    fn wrong_baud_gives_framing_errors() {
        let cap = line(1e6, 115200.0, b"Hello world", Parity::None, 1);
        let anns = decode(&cap, &UartCfg::new(0, 57600.0));
        assert!(anns.iter().any(|a| a.kind == ann::UART_FRAME_ERR || a.kind == ann::UART_BREAK));
    }

    #[test]
    fn guesses_baud() {
        let cap = line(4e6, 115200.0, b"The quick brown fox", Parity::None, 1);
        assert_eq!(guess_baud(&cap, 0), 115200.0);
        let cap = line(1e6, 9600.0, b"UUUUUUUU", Parity::None, 1);
        assert_eq!(guess_baud(&cap, 0), 9600.0);
    }

    #[test]
    fn inverted_line() {
        let sr = 1e6;
        let mut t = Tracks::new(sr);
        t.set_initial(0, true);
        let mut at = 50e-6;
        for &b in b"ok" {
            at = t.uart_byte(0, at, 19200.0, b, Parity::None, 1);
        }
        let mut cap = t.render(at + 50e-6);
        for s in &mut cap.samples {
            *s ^= 1;
        }
        cap.rebuild_summary();
        let mut cfg = UartCfg::new(0, 19200.0);
        cfg.invert = true;
        let vals: Vec<u8> = decode(&cap, &cfg).iter().map(|a| a.value as u8).collect();
        assert_eq!(vals, b"ok");
    }
}

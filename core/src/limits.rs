//! Hard limits on untrusted input (VCD files and share links). The web
//! bridge mirrors these so it can refuse early with the same wording.

/// Most samples a capture made from an import or a link may hold (128 Mi).
pub const MAX_SAMPLES: u64 = 128 << 20;

/// Fastest sample rate accepted anywhere: 1 GHz.
pub const MAX_SAMPLERATE: f64 = 1e9;
/// Slowest sample rate accepted by `wl_capture_new`: 1 Hz.
pub const MIN_SAMPLERATE: f64 = 1.0;

/// Slowest rate a VCD file may have: below it, the export's 64-bit stamps could overflow.
pub const MIN_IMPORT_RATE: f64 = 1e-9;

/// UART baud rate range, in bits per second.
pub const MIN_BAUD: f64 = 50.0;
pub const MAX_BAUD: f64 = 20e6;
/// CAN bit rate range, in bits per second.
pub const MIN_CAN_BITRATE: f64 = 10e3;
pub const MAX_CAN_BITRATE: f64 = 1e6;

/// Largest VCD file (64 MiB).
pub const VCD_MAX_BYTES: usize = 64 << 20;
/// Longest line in a VCD file (64 KiB).
pub const VCD_MAX_LINE: usize = 64 << 10;
/// Most `$var` declarations in a VCD file.
pub const VCD_MAX_VARS: usize = 1024;
/// Most value changes (and, separately, timestamps) in a VCD file (16 Mi).
pub const VCD_MAX_CHANGES: usize = 16 << 20;
/// Longest channel name kept, in characters.
pub const NAME_MAX_CHARS: usize = 64;

/// 1204 -> "1,204".
pub fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comma_groups() {
        assert_eq!(commas(0), "0");
        assert_eq!(commas(999), "999");
        assert_eq!(commas(1204), "1,204");
        assert_eq!(commas(1_000_000), "1,000,000");
    }
}

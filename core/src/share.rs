//! Compact binary form of a capture for share links: only the changes are
//! stored, so idle stretches cost nothing. The page deflates the bytes and
//! puts them in the URL fragment, which never reaches a server.
//!
//! Layout: b"WLA1", samplerate f64 LE, length (LEB128), first sample, then
//! for every change: gap since the previous change (LEB128), new sample.

use crate::capture::Capture;
use crate::limits::{MAX_SAMPLERATE, MAX_SAMPLES, commas};

const MAGIC: &[u8; 4] = b"WLA1";

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

#[derive(Debug, PartialEq)]
enum VarintError {
    Truncated,
    TooLong,
}

fn get_varint(b: &[u8], i: &mut usize) -> Result<u64, VarintError> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*i).ok_or(VarintError::Truncated)?;
        *i += 1;
        let bits = (byte & 0x7F) as u64;
        // The tenth byte may only carry the top bit of a u64.
        if shift == 63 && bits > 1 {
            return Err(VarintError::TooLong);
        }
        v |= bits << shift;
        if byte & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err(VarintError::TooLong)
}

/// Read a varint that starts at `*i`, naming that offset in any error.
fn read_varint(b: &[u8], i: &mut usize) -> Result<u64, String> {
    let at = *i;
    get_varint(b, i).map_err(|e| match e {
        VarintError::Truncated => format!("link is cut off at byte {}", commas(b.len() as u64)),
        VarintError::TooLong => format!("link damaged at byte {} (number too long)", commas(at as u64)),
    })
}

fn cut_off(b: &[u8]) -> String {
    format!("link is cut off at byte {}", commas(b.len() as u64))
}

pub fn encode(cap: &Capture, nch: u8) -> Vec<u8> {
    let mask = ((1u16 << nch.clamp(1, 8)) - 1) as u8;
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&cap.samplerate.to_le_bytes());
    put_varint(&mut out, cap.len() as u64);
    if cap.is_empty() {
        return out;
    }
    let mut prev = cap.samples[0] & mask;
    out.push(prev);
    let (mut pos, mut last) = (0usize, 0usize);
    while let Some(j) = cap.find_change(mask, prev, pos) {
        let v = cap.samples[j] & mask;
        put_varint(&mut out, (j - last) as u64);
        out.push(v);
        prev = v;
        last = j;
        pos = j;
    }
    out
}

pub fn decode(b: &[u8]) -> Result<Capture, String> {
    if b.len() < 4 || &b[..4] != MAGIC {
        return Err("not a webla capture link".into());
    }
    if b.len() < 13 {
        return Err(cut_off(b));
    }
    let sr = f64::from_le_bytes(b[4..12].try_into().unwrap());
    if !(sr.is_finite() && sr > 0.0 && sr <= MAX_SAMPLERATE) {
        return Err("link damaged at byte 4 (bad sample rate)".into());
    }
    let mut i = 12;
    let n = read_varint(b, &mut i)?;
    if n > MAX_SAMPLES {
        return Err(format!(
            "link describes {} samples, more than the {} allowed",
            commas(n),
            commas(MAX_SAMPLES)
        ));
    }
    let n = n as usize;
    if n == 0 {
        return Ok(Capture::from_samples(Vec::new(), sr));
    }
    let mut level = *b.get(i).ok_or_else(|| cut_off(b))?;
    i += 1;
    let mut samples = vec![0u8; n];
    let mut at = 0usize;
    while i < b.len() {
        let start = i;
        let gap = read_varint(b, &mut i)?;
        let v = *b.get(i).ok_or_else(|| cut_off(b))?;
        i += 1;
        // Compared as u64 so a huge gap cannot wrap on a 32-bit target.
        let next = (at as u64)
            .checked_add(gap)
            .filter(|&x| x <= n as u64)
            .ok_or_else(|| format!("link damaged at byte {} (change beyond the end of the capture)", commas(start as u64)))?
            as usize;
        samples[at..next].fill(level);
        at = next;
        level = v;
    }
    samples[at..].fill(level);
    Ok(Capture::from_samples(samples, sr))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_both_demos_compactly() {
        for cap in [crate::demo::demo_capture(), crate::demo::demo_sensors()] {
            let enc = encode(&cap, 8);
            let back = decode(&enc).unwrap();
            assert_eq!(back.samples, cap.samples);
            assert_eq!(back.samplerate, cap.samplerate);
            assert!(enc.len() * 10 < cap.len(), "{} bytes for {} samples", enc.len(), cap.len());
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert!(decode(b"nope").is_err());
        let mut enc = encode(&crate::demo::demo_capture(), 8);
        enc.truncate(enc.len() - 1);
        assert!(decode(&enc).is_err());
        // A gap pointing past the end.
        let mut bad = encode(&Capture::from_samples(vec![0, 1, 0], 1e6), 8);
        bad.extend([0x7F, 1]);
        assert!(decode(&bad).is_err());
    }

    #[test]
    fn varints() {
        let mut v = Vec::new();
        for x in [0u64, 1, 127, 128, 300, u32::MAX as u64, u64::MAX >> 1] {
            put_varint(&mut v, x);
        }
        let mut i = 0;
        for x in [0u64, 1, 127, 128, 300, u32::MAX as u64, u64::MAX >> 1] {
            assert_eq!(get_varint(&v, &mut i), Ok(x));
        }
        let mut v = Vec::new();
        put_varint(&mut v, u64::MAX);
        assert_eq!(get_varint(&v, &mut 0), Ok(u64::MAX));
    }

    fn header(n: u64) -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        b.extend_from_slice(&1e6f64.to_le_bytes());
        put_varint(&mut b, n);
        b
    }

    #[test]
    fn sample_cap_is_exact() {
        // Just over: refused before anything is allocated.
        let err = decode(&header(MAX_SAMPLES + 1)).unwrap_err();
        assert!(err.contains("134,217,729 samples") && err.contains("134,217,728 allowed"), "{err}");
        // At the cap: accepted (an empty capture of the maximum size).
        let mut ok = header(MAX_SAMPLES);
        ok.push(0);
        assert_eq!(decode(&ok).unwrap().len() as u64, MAX_SAMPLES);
    }

    #[test]
    fn every_truncation_is_an_error_or_a_valid_prefix() {
        let full = encode(&Capture::from_samples(vec![0, 0, 1, 1, 0, 1, 1, 1, 0], 1e6), 8);
        for len in 0..full.len() {
            match decode(&full[..len]) {
                Ok(c) => assert!(len >= 13 && c.len() == 9, "prefix {len} decoded"),
                Err(e) => assert!(!e.is_empty()),
            }
        }
        for len in 4..13 {
            let e = decode(&full[..len]).unwrap_err();
            assert!(e.contains(&format!("cut off at byte {len}")), "{e}");
        }
        assert!(decode(&full).is_ok());
    }

    #[test]
    fn overlong_varint_names_its_byte() {
        let mut b = MAGIC.to_vec();
        b.extend_from_slice(&1e6f64.to_le_bytes());
        b.extend([0xFF; 12]);
        let e = decode(&b).unwrap_err();
        assert!(e.contains("damaged at byte 12") && e.contains("too long"), "{e}");
        // Ten bytes whose last one overflows a u64.
        let mut b = header(5);
        b.push(0);
        b.extend([0xFF; 9]);
        b.push(0x02);
        b.push(0);
        let e = decode(&b).unwrap_err();
        assert!(e.contains("too long"), "{e}");
    }

    #[test]
    fn huge_gap_is_refused_with_its_offset() {
        let mut b = header(3);
        b.push(0);
        let at = b.len();
        put_varint(&mut b, u64::MAX);
        b.push(1);
        let e = decode(&b).unwrap_err();
        assert!(e.contains(&format!("byte {at}")) && e.contains("beyond the end"), "{e}");
    }
}

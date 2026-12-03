//! Compact binary form of a capture for share links: only the changes are
//! stored, so idle stretches cost nothing. The page deflates the bytes and
//! puts them in the URL fragment, which never reaches a server.
//!
//! Layout: b"WLA1", samplerate f64 LE, length (LEB128), first sample, then
//! for every change: gap since the previous change (LEB128), new sample.

use crate::capture::Capture;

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

fn get_varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*i)?;
        *i += 1;
        v |= ((byte & 0x7F) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some(v);
        }
    }
    None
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

/// Largest capture a link may expand to (256 Mi samples).
const MAX_SAMPLES: u64 = 256 << 20;

pub fn decode(b: &[u8]) -> Result<Capture, String> {
    if b.len() < 13 || &b[..4] != MAGIC {
        return Err("not a webla capture link".into());
    }
    let sr = f64::from_le_bytes(b[4..12].try_into().unwrap());
    if !(sr.is_finite() && sr > 0.0 && sr <= 1e9) {
        return Err("bad sample rate in link".into());
    }
    let mut i = 12;
    let n = get_varint(b, &mut i).ok_or("truncated link")?;
    if n > MAX_SAMPLES {
        return Err(format!("link describes {n} samples, more than the {MAX_SAMPLES} allowed"));
    }
    let n = n as usize;
    let mut samples = vec![0u8; n];
    if n == 0 {
        return Ok(Capture::from_samples(samples, sr));
    }
    let mut level = *b.get(i).ok_or("truncated link")?;
    i += 1;
    let mut at = 0usize;
    while i < b.len() {
        let gap = get_varint(b, &mut i).ok_or("truncated link")? as usize;
        let v = *b.get(i).ok_or("truncated link")?;
        i += 1;
        let next = at.checked_add(gap).filter(|&x| x <= n).ok_or("change beyond the end of the capture")?;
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
            assert_eq!(get_varint(&v, &mut i), Some(x));
        }
    }
}

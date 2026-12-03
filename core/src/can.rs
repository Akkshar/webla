//! CAN 2.0A/B decoder for a logic-level bus signal (a transceiver's RX
//! pin, or CAN_H through a comparator). Dominant = 0 (low), recessive = 1.
//!
//! Each frame starts at a dominant edge after the bus has been recessive
//! for at least 10 bit times. Bits are sampled at the sample point and the
//! bit clock re-synchronises on every recessive-to-dominant edge, as a CAN
//! controller does. After five equal bits the sixth is a stuff bit and is
//! dropped (a sixth equal bit is a stuff error). The CRC-15 is checked over
//! the de-stuffed bits from SOF to the end of the data field.
//!
//! Rows: 0 frame fields (ID, DLC, CRC, ACK), 1 data bytes, 2 errors.

use crate::ann::{self, Ann};
use crate::capture::Capture;

#[derive(Clone, Copy, Debug)]
pub struct CanCfg {
    pub ch: u8,
    pub bitrate: f64,
    /// Fraction of the bit time where it is sampled (0.5-0.9).
    pub sample_point: f64,
    pub invert: bool,
}

impl CanCfg {
    pub fn new(ch: u8, bitrate: f64) -> Self {
        CanCfg {
            ch,
            bitrate,
            sample_point: 0.75,
            invert: false,
        }
    }
}

/// CAN CRC-15, polynomial 0x4599, over a bit sequence.
pub fn crc15(bits: impl IntoIterator<Item = bool>) -> u16 {
    let mut crc = 0u16;
    for b in bits {
        let next = b ^ (crc >> 14 & 1 == 1);
        crc = (crc << 1) & 0x7FFF;
        if next {
            crc ^= 0x4599;
        }
    }
    crc
}

struct Reader<'a> {
    cap: &'a Capture,
    mask: u8,
    invert: bool,
    bit: f64,
    sp: f64,
    /// Expected start of the next bit (samples).
    start: f64,
    /// Bits since the last stuff check, and their value.
    run: u32,
    last: bool,
    /// De-stuffed bits from SOF, for the CRC.
    crc_bits: Vec<bool>,
    stuffing: bool,
}

enum ReadErr {
    End,
    Stuff(usize),
    /// What looked like SOF was not dominant at the sample point.
    Glitch(usize),
}

impl Reader<'_> {
    fn level(&self, i: usize) -> bool {
        (self.cap.samples[i] & self.mask != 0) != self.invert
    }

    /// One raw bit: resync on a recessive->dominant edge near the expected
    /// bit start, then sample. Returns (value, bit start, bit end).
    fn raw(&mut self) -> Result<(bool, usize, usize), ReadErr> {
        let n = self.cap.len() as f64;
        let lo = (self.start - 0.45 * self.bit).max(0.0) as usize;
        let hi = self.start + 0.45 * self.bit;
        if hi < n && lo < self.cap.len() {
            let v = self.cap.samples[lo] & self.mask;
            if let Some(e) = self.cap.find_change(self.mask, v, lo) {
                if (e as f64) < hi && e > 0 && self.level(e - 1) && !self.level(e) {
                    self.start = e as f64;
                }
            }
        }
        let at = self.start + self.sp * self.bit;
        if at >= n {
            return Err(ReadErr::End);
        }
        let v = self.level(at as usize);
        let s = self.start as usize;
        self.start += self.bit;
        Ok((v, s, self.start as usize))
    }

    /// One de-stuffed bit (while stuffing is on).
    fn bit(&mut self) -> Result<(bool, usize, usize), ReadErr> {
        let (v, s, e) = self.raw()?;
        if self.stuffing {
            if self.run == 5 {
                // This was a stuff bit: it must differ, and it is dropped.
                if v == self.last {
                    return Err(ReadErr::Stuff(s));
                }
                self.last = v;
                self.run = 1;
                return self.bit();
            }
            if v == self.last {
                self.run += 1;
            } else {
                self.last = v;
                self.run = 1;
            }
            self.crc_bits.push(v);
        }
        Ok((v, s, e))
    }

    fn field(&mut self, n: u32) -> Result<(u32, usize, usize), ReadErr> {
        let mut v = 0;
        let (mut s0, mut e0) = (0, 0);
        for i in 0..n {
            let (b, s, e) = self.bit()?;
            if i == 0 {
                s0 = s;
            }
            e0 = e;
            v = v << 1 | u32::from(b);
        }
        Ok((v, s0, e0))
    }
}

pub fn decode(cap: &Capture, cfg: &CanCfg) -> Vec<Ann> {
    let mut out = Vec::new();
    let bit = cap.samplerate / cfg.bitrate;
    if cap.is_empty() || bit < 3.0 {
        return out;
    }
    let mask = 1u8 << cfg.ch;
    let recessive = if cfg.invert { 0 } else { mask };
    let idle = (10.0 * bit) as usize;
    let mut pos = 0usize;

    while let Some(sof) = cap.find_change(mask, recessive, pos) {
        // The bus must have been recessive for 10 bits (or since capture start).
        let quiet_since = cap.find_change_rev(mask, recessive, sof).map_or(0, |i| i + 1);
        if sof - quiet_since < idle && quiet_since != 0 {
            match cap.find_change(mask, recessive ^ mask, sof) {
                Some(p) => {
                    pos = p;
                    continue;
                }
                None => break,
            }
        }
        let mut r = Reader {
            cap,
            mask,
            invert: cfg.invert,
            bit,
            sp: cfg.sample_point.clamp(0.5, 0.9),
            start: sof as f64,
            run: 0,
            last: true,
            crc_bits: Vec::new(),
            stuffing: true,
        };
        match frame(&mut r, &mut out) {
            Ok(end) => pos = end,
            Err(ReadErr::Stuff(at)) => {
                out.push(Ann::new(at, at + bit as usize, ann::CAN_STUFF_ERR, 0, 2));
                pos = at + bit as usize;
            }
            Err(ReadErr::Glitch(at)) => pos = at + 1,
            Err(ReadErr::End) => break,
        }
        // Skip to the next recessive stretch before looking for a new SOF.
        match cap.find_change(mask, recessive ^ mask, pos.min(cap.len().saturating_sub(1))) {
            Some(p) if p > pos => pos = p,
            _ => {}
        }
    }
    out
}

/// Decode one frame starting at SOF. Returns the sample after EOF.
fn frame(r: &mut Reader, out: &mut Vec<Ann>) -> Result<usize, ReadErr> {
    let (sof, s_sof, _) = r.bit()?;
    if sof {
        return Err(ReadErr::Glitch(s_sof));
    }
    let (id_a, id_s, _) = r.field(11)?;
    let (srr_rtr, _, _) = r.bit()?;
    let (ide, _, _) = r.bit()?;
    let (id, ext, rtr, id_e) = if ide {
        let (id_b, _, _) = r.field(18)?;
        let (rtr, _, e) = r.bit()?;
        r.field(2)?; // r1, r0
        (id_a << 18 | id_b, true, rtr, e)
    } else {
        let (_, _, e) = r.bit()?; // r0
        (id_a, false, srr_rtr, e)
    };
    let kind = if ext { ann::CAN_ID_EXT } else { ann::CAN_ID };
    out.push(Ann::new(id_s.min(s_sof), id_e, kind, id, 0));
    if rtr {
        out.push(Ann::new(id_e.saturating_sub(1), id_e, ann::CAN_RTR, 0, 0));
    }
    let (dlc, dlc_s, dlc_e) = r.field(4)?;
    out.push(Ann::new(dlc_s, dlc_e, ann::CAN_DLC, dlc, 0));
    let n = if rtr { 0 } else { dlc.min(8) };
    let mut data_end = dlc_e;
    for _ in 0..n {
        let (b, s, e) = r.field(8)?;
        out.push(Ann::new(s, e, ann::CAN_DATA, b, 1));
        data_end = e;
    }
    let want = crc15(r.crc_bits.iter().copied());
    let (crc, crc_s, crc_e) = r.field(15)?;
    let kind = if crc as u16 == want { ann::CAN_CRC_OK } else { ann::CAN_CRC_BAD };
    out.push(Ann::new(crc_s.max(data_end), crc_e, kind, if kind == ann::CAN_CRC_OK { crc } else { want as u32 }, 0));
    // Stuffing covers the CRC too: five equal CRC bits are followed by a
    // stuff bit before the (unstuffed) delimiter.
    if r.run == 5 {
        let (v, s, _) = r.raw()?;
        if v == r.last {
            return Err(ReadErr::Stuff(s));
        }
    }
    r.stuffing = false;
    let (delim, ds, de) = r.raw()?;
    if !delim {
        out.push(Ann::new(ds, de, ann::CAN_FORM_ERR, 0, 2));
    }
    let (ack, as_, ae) = r.raw()?;
    out.push(Ann::new(as_, ae, if ack { ann::CAN_NAK } else { ann::CAN_ACK }, 0, 0));
    let (_, _, mut end) = r.raw()?; // ACK delimiter
    for _ in 0..7 {
        match r.raw() {
            Ok((true, _, e)) => end = e,
            Ok((false, s, e)) => {
                out.push(Ann::new(s, e, ann::CAN_FORM_ERR, 1, 2));
                return Ok(e);
            }
            Err(_) => break,
        }
    }
    Ok(end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::Tracks;

    fn fields(anns: &[Ann]) -> Vec<(u16, u32)> {
        anns.iter().map(|a| (a.kind, a.value)).collect()
    }

    #[test]
    fn crc15_known_vector() {
        // Standard frame ID 0x123, DLC 0, no data: bits SOF..DLC.
        let mut bits = vec![false];
        bits.extend((0..11).rev().map(|i| 0x123 >> i & 1 == 1));
        bits.extend([false, false, false]); // RTR, IDE, r0
        bits.extend([false; 4]); // DLC 0
        let c = crc15(bits.iter().copied());
        assert!(c < 0x8000);
        // CRC appended to the message gives a zero remainder.
        let mut all = bits.clone();
        all.extend((0..15).rev().map(|i| c >> i & 1 == 1));
        assert_eq!(crc15(all), 0);
    }

    #[test]
    fn standard_extended_and_rtr_frames() {
        let mut t = Tracks::new(8e6);
        t.set_initial(0, true);
        let mut at = 50e-6;
        at = t.can_frame(0, at, 500e3, 0x123, false, false, &[0xDE, 0xAD, 0xBE, 0xEF], true);
        at = t.can_frame(0, at + 30e-6, 500e3, 0x1ABCDEF0 & 0x1FFF_FFFF, true, false, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01], true);
        at = t.can_frame(0, at + 30e-6, 500e3, 0x7FF, false, true, &[], false);
        let anns = decode(&t.render(at + 50e-6), &CanCfg::new(0, 500e3));
        let f = fields(&anns);
        assert_eq!(&f[..8], &[
            (ann::CAN_ID, 0x123),
            (ann::CAN_DLC, 4),
            (ann::CAN_DATA, 0xDE),
            (ann::CAN_DATA, 0xAD),
            (ann::CAN_DATA, 0xBE),
            (ann::CAN_DATA, 0xEF),
            (ann::CAN_CRC_OK, f[6].1),
            (ann::CAN_ACK, 0),
        ]);
        assert!(f.contains(&(ann::CAN_ID_EXT, 0x1ABCDEF0)));
        assert_eq!(f.iter().filter(|x| x.0 == ann::CAN_CRC_OK).count(), 3, "{f:?}");
        assert!(f.contains(&(ann::CAN_RTR, 0)));
        assert!(f.contains(&(ann::CAN_NAK, 0)));
        assert!(!f.iter().any(|x| x.0 == ann::CAN_STUFF_ERR || x.0 == ann::CAN_FORM_ERR));
    }

    #[test]
    fn stuffing_heavy_payload_and_clock_drift() {
        // All-zero and all-one bytes force many stuff bits; the sender runs
        // 1 % fast, so the decoder must re-synchronise on edges.
        let mut t = Tracks::new(10e6);
        t.set_initial(0, true);
        let at = t.can_frame(0, 40e-6, 250e3 * 1.01, 0x000, false, false, &[0x00, 0xFF, 0x00, 0xFF, 0x00], true);
        let anns = decode(&t.render(at + 60e-6), &CanCfg::new(0, 250e3));
        let data: Vec<u32> = anns.iter().filter(|a| a.kind == ann::CAN_DATA).map(|a| a.value).collect();
        assert_eq!(data, vec![0x00, 0xFF, 0x00, 0xFF, 0x00]);
        assert!(anns.iter().any(|a| a.kind == ann::CAN_CRC_OK));
    }

    #[test]
    fn corrupted_crc_is_caught() {
        let mut t = Tracks::new(8e6);
        t.set_initial(0, true);
        let at = t.can_frame_with(0, 40e-6, 500e3, 0x0A5, false, false, &[0x11, 0x22], true, 3);
        let anns = decode(&t.render(at + 60e-6), &CanCfg::new(0, 500e3));
        assert!(anns.iter().any(|a| a.kind == ann::CAN_CRC_BAD), "{:?}", fields(&anns));
    }
}

//! I²C decoder (7-bit addressing). Everything lands on row 0.

use crate::ann::{self, Ann};
use crate::capture::Capture;

pub fn decode(cap: &Capture, scl_ch: u8, sda_ch: u8) -> Vec<Ann> {
    let mut out = Vec::new();
    if cap.is_empty() || scl_ch == sda_ch {
        return out;
    }
    let scl = 1u8 << scl_ch;
    let sda = 1u8 << sda_ch;
    let mask = scl | sda;

    let mut prev = cap.samples[0] & mask;
    let mut pos = 0;
    let mut in_tx = false;
    let mut first_byte = false;
    let mut bits = 0u32;
    let mut nbits = 0;
    let mut byte_start = 0;
    let mut pending_ack: Option<(usize, bool)> = None; // (start, nak)

    let close_ack = |out: &mut Vec<Ann>, pending: &mut Option<(usize, bool)>, at: usize| {
        if let Some((s, nak)) = pending.take() {
            let kind = if nak { ann::I2C_NAK } else { ann::I2C_ACK };
            out.push(Ann::new(s, at, kind, 0, 0));
        }
    };

    while let Some(j) = cap.find_change(mask, prev, pos) {
        let cur = cap.samples[j] & mask;
        let (scl_p, scl_c) = (prev & scl != 0, cur & scl != 0);
        let (sda_p, sda_c) = (prev & sda != 0, cur & sda != 0);

        if scl_p && scl_c {
            if sda_p && !sda_c {
                close_ack(&mut out, &mut pending_ack, j);
                let kind = if in_tx { ann::I2C_RESTART } else { ann::I2C_START };
                out.push(Ann::new(j, j + 1, kind, 0, 0));
                in_tx = true;
                first_byte = true;
                bits = 0;
                nbits = 0;
            } else if !sda_p && sda_c {
                close_ack(&mut out, &mut pending_ack, j);
                out.push(Ann::new(j, j + 1, ann::I2C_STOP, 0, 0));
                in_tx = false;
                nbits = 0;
            }
        } else if !scl_p && scl_c && in_tx {
            if nbits == 0 {
                close_ack(&mut out, &mut pending_ack, j);
                byte_start = j;
            }
            if nbits < 8 {
                bits = (bits << 1) | u32::from(sda_c);
                nbits += 1;
            } else {
                let (kind, value) = if first_byte {
                    let k = if bits & 1 == 1 { ann::I2C_ADDR_R } else { ann::I2C_ADDR_W };
                    (k, bits >> 1)
                } else {
                    (ann::I2C_DATA, bits)
                };
                out.push(Ann::new(byte_start, j, kind, value, 0));
                pending_ack = Some((j, sda_c));
                first_byte = false;
                bits = 0;
                nbits = 0;
            }
        } else if scl_p && !scl_c {
            close_ack(&mut out, &mut pending_ack, j);
        }
        prev = cur;
        pos = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::Tracks;

    #[test]
    fn write_then_read_with_restart() {
        let mut t = Tracks::new(4e6);
        t.set_initial(0, true);
        t.set_initial(1, true);
        let q = 2.5e-6;
        let mut at = t.i2c_start(0, 1, 20e-6, q);
        at = t.i2c_byte(0, 1, at, q, 0x50 << 1, true);
        at = t.i2c_byte(0, 1, at, q, 0x10, true);
        at = t.i2c_restart(0, 1, at, q);
        at = t.i2c_byte(0, 1, at, q, (0x50 << 1) | 1, true);
        at = t.i2c_byte(0, 1, at, q, 0xA5, true);
        at = t.i2c_byte(0, 1, at, q, 0x5A, false);
        at = t.i2c_stop(0, 1, at, q);
        let cap = t.render(at + 20e-6);

        let got: Vec<(u16, u32)> = decode(&cap, 0, 1).iter().map(|a| (a.kind, a.value)).collect();
        use crate::ann::*;
        assert_eq!(
            got,
            vec![
                (I2C_START, 0),
                (I2C_ADDR_W, 0x50),
                (I2C_ACK, 0),
                (I2C_DATA, 0x10),
                (I2C_ACK, 0),
                (I2C_RESTART, 0),
                (I2C_ADDR_R, 0x50),
                (I2C_ACK, 0),
                (I2C_DATA, 0xA5),
                (I2C_ACK, 0),
                (I2C_DATA, 0x5A),
                (I2C_NAK, 0),
                (I2C_STOP, 0),
            ]
        );
    }

    #[test]
    fn spans_are_ordered_and_non_empty() {
        let cap = crate::demo::demo_capture();
        let anns = decode(&cap, crate::demo::I2C_SCL, crate::demo::I2C_SDA);
        assert!(!anns.is_empty());
        for w in anns.windows(2) {
            assert!(w[0].start <= w[1].start, "{w:?}");
        }
        assert!(anns.iter().all(|a| a.end > a.start));
    }
}

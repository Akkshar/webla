//! Dallas/Maxim 1-Wire decoder (standard speed), with DS18B20 extras:
//! command names, the scratchpad temperature and its CRC check.
//! Rows: 0 bus (reset, presence, bytes), 1 meaning (temperature, CRC).
//!
//! Every slot starts with the bus pulled low. A low pulse of 480 µs or
//! more is a reset; a low pulse right after a reset is the presence reply;
//! otherwise a short low (< 15 µs) reads as 1 and a longer one as 0, bytes
//! least significant bit first.

use crate::ann::{self, Ann};
use crate::capture::Capture;

pub const CMD_SEARCH_ROM: u8 = 0xF0;
pub const CMD_READ_ROM: u8 = 0x33;
pub const CMD_MATCH_ROM: u8 = 0x55;
pub const CMD_SKIP_ROM: u8 = 0xCC;
pub const CMD_ALARM_SEARCH: u8 = 0xEC;
pub const FN_READ_SCRATCHPAD: u8 = 0xBE;

#[derive(PartialEq, Clone, Copy)]
enum Phase {
    Idle,
    AfterReset,
    Rom,
    RomCode(u8),
    Function,
    Data,
    Search,
}

/// Dallas/Maxim CRC-8 (polynomial x^8 + x^5 + x^4 + 1, reflected 0x8C).
pub fn crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in bytes {
        let mut v = b;
        for _ in 0..8 {
            let mix = (crc ^ v) & 1;
            crc >>= 1;
            if mix != 0 {
                crc ^= 0x8C;
            }
            v >>= 1;
        }
    }
    crc
}

pub fn decode(cap: &Capture, ch: u8) -> Vec<Ann> {
    let mut out = Vec::new();
    if cap.is_empty() || cap.samplerate < 100e3 {
        return out;
    }
    let mask = 1u8 << ch;
    let us = |n: usize| n as f64 * 1e6 / cap.samplerate;

    let mut phase = Phase::Idle;
    let mut last_reset_end = 0usize;
    let mut bits = 0u32;
    let mut nbits = 0;
    let mut byte_start = 0usize;
    let mut function = 0u8;
    let mut data: Vec<(usize, usize, u8)> = Vec::new();
    // Start from the first idle-high sample.
    let Some(mut pos) = cap.find_change(mask, 0, 0) else {
        return out;
    };

    let flush_scratchpad = |out: &mut Vec<Ann>, function: u8, data: &[(usize, usize, u8)]| {
        if function != FN_READ_SCRATCHPAD || data.len() < 2 {
            return;
        }
        let raw = i16::from_le_bytes([data[0].2, data[1].2]);
        out.push(Ann::new(data[0].0, data[1].1, ann::OW_TEMP, raw as u16 as u32, 1));
        if data.len() >= 9 {
            let bytes: Vec<u8> = data[..8].iter().map(|d| d.2).collect();
            let want = crc8(&bytes);
            let kind = if want == data[8].2 { ann::OW_CRC_OK } else { ann::OW_CRC_BAD };
            out.push(Ann::new(data[8].0, data[8].1, kind, want as u32, 1));
        }
    };

    while let Some(fall) = cap.find_change(mask, mask, pos) {
        let Some(rise) = cap.find_change(mask, 0, fall) else {
            break;
        };
        let low = us(rise - fall);
        pos = rise;
        if low >= 400.0 {
            flush_scratchpad(&mut out, function, &data);
            out.push(Ann::new(fall, rise, ann::OW_RESET, 0, 0));
            phase = Phase::AfterReset;
            last_reset_end = rise;
            nbits = 0;
            bits = 0;
            data.clear();
            function = 0;
            continue;
        }
        if phase == Phase::AfterReset {
            let gap = us(fall - last_reset_end);
            if (5.0..=80.0).contains(&gap) && (50.0..=300.0).contains(&low) {
                out.push(Ann::new(fall, rise, ann::OW_PRESENCE, 0, 0));
                phase = Phase::Rom;
                continue;
            }
            out.push(Ann::new(last_reset_end, fall, ann::OW_NO_PRESENCE, 0, 0));
            phase = Phase::Rom;
        }
        if phase == Phase::Idle || phase == Phase::Search {
            continue; // bits outside a transaction, or search triplets
        }
        // A data slot.
        if nbits == 0 {
            byte_start = fall;
        }
        if low < 15.0 {
            bits |= 1 << nbits;
        }
        nbits += 1;
        if nbits < 8 {
            continue;
        }
        let b = bits as u8;
        // The slot runs ~60 µs from its falling edge.
        let end = (rise + (cap.samplerate * 45e-6) as usize).min(cap.len());
        let (kind, next) = match phase {
            Phase::Rom => match b {
                CMD_MATCH_ROM | CMD_READ_ROM => (ann::OW_ROM_CMD, Phase::RomCode(8)),
                CMD_SKIP_ROM => (ann::OW_ROM_CMD, Phase::Function),
                CMD_SEARCH_ROM | CMD_ALARM_SEARCH => (ann::OW_ROM_CMD, Phase::Search),
                _ => (ann::OW_ROM_CMD, Phase::Function),
            },
            Phase::RomCode(1) => (ann::OW_ROM_BYTE, Phase::Function),
            Phase::RomCode(n) => (ann::OW_ROM_BYTE, Phase::RomCode(n - 1)),
            Phase::Function => {
                function = b;
                (ann::OW_FUNC_CMD, Phase::Data)
            }
            _ => {
                data.push((byte_start, end, b));
                (ann::OW_DATA, Phase::Data)
            }
        };
        out.push(Ann::new(byte_start, end, kind, b as u32, 0));
        phase = next;
        bits = 0;
        nbits = 0;
    }
    flush_scratchpad(&mut out, function, &data);
    out.sort_by_key(|a| (a.start, a.row));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::{self, Tracks};

    #[test]
    fn crc8_matches_the_datasheet_example() {
        // Maxim AN27: ROM 02 1C B8 01 00 00 00 has CRC A2.
        assert_eq!(crc8(&[0x02, 0x1C, 0xB8, 0x01, 0x00, 0x00, 0x00]), 0xA2);
    }

    #[test]
    fn ds18b20_read_scratchpad() {
        let mut t = Tracks::new(2e6);
        t.set_initial(0, true);
        let pad = demo::ds18b20_scratchpad(23.5);
        let end = t.onewire_read_scratchpad(0, 50e-6, &pad);
        let cap = t.render(end + 100e-6);
        let anns = decode(&cap, 0);
        let kinds: Vec<u16> = anns.iter().filter(|a| a.row == 0).map(|a| a.kind).collect();
        assert_eq!(&kinds[..4], &[ann::OW_RESET, ann::OW_PRESENCE, ann::OW_ROM_CMD, ann::OW_FUNC_CMD]);
        let bytes: Vec<u8> = anns.iter().filter(|a| a.kind == ann::OW_DATA).map(|a| a.value as u8).collect();
        assert_eq!(bytes, pad.to_vec());
        let temp = anns.iter().find(|a| a.kind == ann::OW_TEMP).unwrap();
        assert_eq!(temp.value as u16 as i16, 376); // 23.5 °C * 16
        assert!(anns.iter().any(|a| a.kind == ann::OW_CRC_OK));
    }

    #[test]
    fn negative_temperature_and_bad_crc() {
        let mut pad = demo::ds18b20_scratchpad(-10.125);
        assert_eq!(i16::from_le_bytes([pad[0], pad[1]]), -162);
        pad[8] ^= 0xFF;
        let mut t = Tracks::new(1e6);
        t.set_initial(0, true);
        let end = t.onewire_read_scratchpad(0, 50e-6, &pad);
        let anns = decode(&t.render(end + 100e-6), 0);
        assert!(anns.iter().any(|a| a.kind == ann::OW_CRC_BAD));
    }

    #[test]
    fn missing_presence_is_reported() {
        let mut t = Tracks::new(1e6);
        t.set_initial(0, true);
        t.set(0, 50e-6, false);
        t.set(0, 600e-6, true); // reset, then nobody answers
        t.onewire_byte(0, 1200e-6, 0xCC);
        let anns = decode(&t.render(2.5e-3), 0);
        assert!(anns.iter().any(|a| a.kind == ann::OW_NO_PRESENCE));
        assert!(anns.iter().any(|a| a.kind == ann::OW_ROM_CMD && a.value == 0xCC));
    }
}

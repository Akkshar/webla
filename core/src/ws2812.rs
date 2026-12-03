//! WS2812 / NeoPixel decoder. Each bit is one high pulse: about 0.4 µs for
//! a 0 and 0.8 µs for a 1, 24 bits per LED in G-R-B order, most significant
//! bit first; a low gap over 50 µs latches the frame. Rows: 0 LEDs (value
//! = index << 24 | 0xRRGGBB, drawn in the LED's own colour), 1 frames and
//! errors.

use crate::ann::{self, Ann};
use crate::capture::Capture;

/// High pulses longer than this are 1 bits.
const ONE_ABOVE_US: f64 = 0.6;
const RESET_US: f64 = 50.0;

pub fn decode(cap: &Capture, ch: u8) -> Vec<Ann> {
    let mut out = Vec::new();
    let sr = cap.samplerate;
    if cap.is_empty() || sr < 3e6 {
        return out; // needs a few samples per 0.4 µs pulse
    }
    let mask = 1u8 << ch;
    let us = |n: usize| n as f64 * 1e6 / sr;

    let mut idx = 0u32;
    let (mut bits, mut nbits) = (0u32, 0);
    let mut led_start = 0usize;
    let mut frame_start: Option<usize> = None;
    let mut last_fall: Option<usize> = None;
    let mut pos = 0;

    let end_frame = |out: &mut Vec<Ann>, start: Option<usize>, end: usize, leds: u32, partial: u32| {
        if let Some(s) = start {
            out.push(Ann::new(s, end, ann::WS_FRAME, leds, 1));
        }
        if partial > 0 {
            out.push(Ann::new(end.saturating_sub(1), end, ann::WS_PARTIAL, partial, 1));
        }
    };

    while let Some(rise) = cap.find_change(mask, 0, pos) {
        if cap.samples[rise] & mask == 0 {
            break;
        }
        let Some(fall) = cap.find_change(mask, mask, rise) else {
            break;
        };
        // A long low gap before this pulse latches the previous frame.
        if let Some(lf) = last_fall {
            if us(rise - lf) > RESET_US {
                end_frame(&mut out, frame_start, lf, idx, nbits);
                frame_start = None;
                idx = 0;
                bits = 0;
                nbits = 0;
            }
        }
        if frame_start.is_none() {
            frame_start = Some(rise);
        }
        if nbits == 0 {
            led_start = rise;
        }
        bits = (bits << 1) | u32::from(us(fall - rise) > ONE_ABOVE_US);
        nbits += 1;
        if nbits == 24 {
            let (g, r, b) = (bits >> 16 & 0xFF, bits >> 8 & 0xFF, bits & 0xFF);
            let rgb = r << 16 | g << 8 | b;
            // The LED's time slot ends where the next bit would start.
            let slot = (sr * 1.25e-6) as usize;
            out.push(Ann::new(led_start, (led_start + 24 * slot).max(fall + 1), ann::WS_LED, idx.min(255) << 24 | rgb, 0));
            idx += 1;
            bits = 0;
            nbits = 0;
        }
        last_fall = Some(fall);
        pos = fall;
    }
    if let Some(lf) = last_fall {
        end_frame(&mut out, frame_start, lf, idx, nbits);
    }
    out.sort_by_key(|a| (a.start, a.row));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::Tracks;

    fn leds(anns: &[Ann]) -> Vec<(u32, u32)> {
        anns.iter().filter(|a| a.kind == ann::WS_LED).map(|a| (a.value >> 24, a.value & 0xFF_FFFF)).collect()
    }

    #[test]
    fn two_frames_of_colours() {
        let mut t = Tracks::new(8e6);
        let a = [0xFF0000, 0x00FF00, 0x0000FF, 0x123456];
        let b = [0xFFFFFF, 0x000000];
        let mut at = t.ws2812_frame(0, 10e-6, &a);
        at = t.ws2812_frame(0, at + 80e-6, &b);
        let anns = decode(&t.render(at + 100e-6), 0);
        assert_eq!(leds(&anns), vec![(0, 0xFF0000), (1, 0x00FF00), (2, 0x0000FF), (3, 0x123456), (0, 0xFFFFFF), (1, 0)]);
        let frames: Vec<u32> = anns.iter().filter(|a| a.kind == ann::WS_FRAME).map(|a| a.value).collect();
        assert_eq!(frames, vec![4, 2]);
    }

    #[test]
    fn works_at_6mhz() {
        let mut t = Tracks::new(6e6);
        let at = t.ws2812_frame(0, 10e-6, &[0xA5C3E1, 0x0F0F0F]);
        let anns = decode(&t.render(at + 100e-6), 0);
        assert_eq!(leds(&anns), vec![(0, 0xA5C3E1), (1, 0x0F0F0F)]);
    }

    #[test]
    fn partial_led_is_flagged() {
        let mut t = Tracks::new(8e6);
        let mut at = t.ws2812_frame(0, 10e-6, &[0x112233]);
        // 5 extra bits, then a reset gap.
        for _ in 0..5 {
            t.set(0, at, true);
            t.set(0, at + 0.4e-6, false);
            at += 1.25e-6;
        }
        let anns = decode(&t.render(at + 100e-6), 0);
        assert!(anns.iter().any(|a| a.kind == ann::WS_PARTIAL && a.value == 5));
    }
}

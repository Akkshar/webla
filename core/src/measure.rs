//! Per-channel timing measurements over a range of samples: edge counts,
//! frequency, period and pulse-width ranges, duty cycle.

use crate::capture::Capture;

/// Field order of the array written by `wl_measure` (web/src/core.js).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stats {
    pub edges: u32,
    pub rising: u32,
    /// Mean of whole periods between rising edges; 0 when unknown.
    pub freq_hz: f64,
    pub period_min_s: f64,
    pub period_max_s: f64,
    /// High time / period over the whole periods measured; NaN when unknown.
    pub duty: f64,
    pub high_min_s: f64,
    pub high_max_s: f64,
    pub low_min_s: f64,
    pub low_max_s: f64,
    /// Level at the start of the range (0 or 1).
    pub start_level: u8,
}

impl Stats {
    pub fn to_array(self) -> [f64; 11] {
        [
            self.edges as f64,
            self.rising as f64,
            self.freq_hz,
            self.period_min_s,
            self.period_max_s,
            self.duty,
            self.high_min_s,
            self.high_max_s,
            self.low_min_s,
            self.low_max_s,
            self.start_level as f64,
        ]
    }
}

/// Stop counting after this many edges so a huge range stays interactive.
const EDGE_CAP: u32 = 2_000_000;

pub fn measure(cap: &Capture, ch: u8, start: usize, end: usize) -> Stats {
    let end = end.min(cap.len());
    let mut st = Stats {
        duty: f64::NAN,
        ..Default::default()
    };
    if start >= end {
        return st;
    }
    let mask = 1u8 << ch;
    let sr = cap.samplerate;
    let secs = |n: usize| n as f64 / sr;
    let mut level = cap.samples[start] & mask != 0;
    st.start_level = u8::from(level);

    let mut pos = start;
    let mut last_edge: Option<usize> = None;
    let mut rises: Vec<usize> = Vec::new();
    let mut high_in_periods = 0usize;
    let (mut pmin, mut pmax) = (usize::MAX, 0usize);
    let (mut hmin, mut hmax, mut lmin, mut lmax) = (usize::MAX, 0usize, usize::MAX, 0usize);
    let mut last_rise: Option<usize> = None;
    let mut high_since_rise = 0usize;

    while let Some(e) = cap.find_change(mask, if level { mask } else { 0 }, pos) {
        if e >= end || st.edges >= EDGE_CAP {
            break;
        }
        st.edges += 1;
        // A whole pulse lies between two edges inside the range.
        if let Some(p) = last_edge {
            let w = e - p;
            if level {
                hmin = hmin.min(w);
                hmax = hmax.max(w);
                high_since_rise += w;
            } else {
                lmin = lmin.min(w);
                lmax = lmax.max(w);
            }
        }
        level = !level;
        if level {
            st.rising += 1;
            if let Some(r) = last_rise {
                let p = e - r;
                pmin = pmin.min(p);
                pmax = pmax.max(p);
                high_in_periods += high_since_rise;
            }
            if rises.is_empty() || rises.len() < 2 {
                rises.push(e);
            } else {
                rises[1] = e;
            }
            last_rise = Some(e);
            high_since_rise = 0;
        }
        last_edge = Some(e);
        pos = e;
    }
    if st.rising >= 2 {
        let span = rises[1] - rises[0];
        st.freq_hz = (st.rising - 1) as f64 / secs(span);
        st.duty = high_in_periods as f64 / span as f64;
        st.period_min_s = secs(pmin);
        st.period_max_s = secs(pmax);
    }
    if hmax > 0 {
        st.high_min_s = secs(hmin);
        st.high_max_s = secs(hmax);
    }
    if lmax > 0 {
        st.low_min_s = secs(lmin);
        st.low_max_s = secs(lmax);
    }
    st
}

/// The edge on `ch` nearest to `at` within `radius` samples, if any.
pub fn nearest_edge(cap: &Capture, ch: u8, at: usize, radius: usize) -> Option<usize> {
    if at >= cap.len() {
        return None;
    }
    let mask = 1u8 << ch;
    let v = cap.samples[at] & mask;
    let fwd = cap.find_change(mask, v, at).filter(|&e| e - at <= radius);
    // Reverse: the last sample before `at` with a different level; the edge
    // is the sample after it.
    let rev = cap.find_change_rev(mask, v, at).map(|i| i + 1).filter(|&e| at - e <= radius);
    match (fwd, rev) {
        (Some(f), Some(r)) => Some(if f - at < at - r { f } else { r }),
        (f, r) => f.or(r),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::{self, Tracks};

    #[test]
    fn pwm_1khz_25pct() {
        let cap = demo::demo_capture();
        let s = measure(&cap, demo::PWM, 0, cap.len());
        assert!((s.freq_hz - 1000.0).abs() < 0.01, "{s:?}");
        assert!((s.duty - 0.25).abs() < 1e-6, "{s:?}");
        assert!((s.high_min_s - 250e-6).abs() < 1e-9 && (s.high_max_s - 250e-6).abs() < 1e-9);
        assert!((s.low_min_s - 750e-6).abs() < 1e-9);
        assert_eq!(s.rising, 49); // the PWM starts high, so its first rise isn't an edge
        assert_eq!(s.start_level, 1);
    }

    #[test]
    fn range_and_no_edges() {
        let mut t = Tracks::new(1e6);
        t.set(0, 100e-6, true);
        t.set(0, 300e-6, false);
        let cap = t.render(1e-3);
        let s = measure(&cap, 0, 0, cap.len());
        assert_eq!((s.edges, s.rising), (2, 1));
        assert_eq!(s.freq_hz, 0.0);
        assert!((s.high_max_s - 200e-6).abs() < 1e-12);
        let quiet = measure(&cap, 0, 400, 900);
        assert_eq!(quiet.edges, 0);
        assert!(quiet.duty.is_nan());
    }

    #[test]
    fn snaps_to_nearest_edge() {
        let mut t = Tracks::new(1e6);
        t.set(0, 100e-6, true);
        t.set(0, 130e-6, false);
        let cap = t.render(1e-3);
        assert_eq!(nearest_edge(&cap, 0, 104, 10), Some(100));
        assert_eq!(nearest_edge(&cap, 0, 96, 10), Some(100));
        assert_eq!(nearest_edge(&cap, 0, 127, 10), Some(130));
        assert_eq!(nearest_edge(&cap, 0, 115, 10), None);
    }
}

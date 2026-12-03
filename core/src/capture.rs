//! Sample storage plus a summary pyramid for fast range queries.
//!
//! One byte per sample, bit n = channel n. The pyramid keeps, for every
//! aligned block, the OR and the AND of all samples in it. A block is
//! constant on a channel when its OR and AND bits agree, which lets the
//! renderer summarise millions of samples per pixel and lets decoders jump
//! over idle stretches without touching the raw bytes.

/// Samples per level-0 block.
pub const BASE: usize = 64;
/// Child blocks per parent block.
pub const FAN: usize = 8;

#[derive(Clone, Debug)]
struct Level {
    size: usize,
    or: Vec<u8>,
    and: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Capture {
    pub samples: Vec<u8>,
    pub samplerate: f64,
    levels: Vec<Level>,
}

impl Capture {
    pub fn new(samplerate: f64) -> Self {
        Self::with_capacity(0, samplerate)
    }

    pub fn with_capacity(capacity: usize, samplerate: f64) -> Self {
        Capture {
            samples: Vec::with_capacity(capacity),
            samplerate,
            levels: Vec::new(),
        }
    }

    pub fn from_samples(samples: Vec<u8>, samplerate: f64) -> Self {
        let mut c = Capture {
            samples,
            samplerate,
            levels: Vec::new(),
        };
        c.update_summary();
        c
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Append samples and extend the summary over any newly completed blocks.
    pub fn extend(&mut self, data: &[u8]) {
        self.samples.extend_from_slice(data);
        self.update_summary();
    }

    /// Bring the pyramid up to date with `samples`. Incremental: only blocks
    /// completed since the last call are folded.
    pub fn update_summary(&mut self) {
        if self.levels.is_empty() {
            self.levels.push(Level {
                size: BASE,
                or: Vec::new(),
                and: Vec::new(),
            });
        }
        let full0 = self.samples.len() / BASE;
        {
            let l0 = &mut self.levels[0];
            while l0.or.len() < full0 {
                let b = l0.or.len();
                let (o, a) = fold(&self.samples[b * BASE..(b + 1) * BASE]);
                l0.or.push(o);
                l0.and.push(a);
            }
        }
        let mut l = 0;
        loop {
            let full = self.levels[l].or.len() / FAN;
            if full == 0 {
                break;
            }
            if self.levels.len() == l + 1 {
                let size = self.levels[l].size * FAN;
                self.levels.push(Level {
                    size,
                    or: Vec::new(),
                    and: Vec::new(),
                });
            }
            let (lo, hi) = self.levels.split_at_mut(l + 1);
            let child = &lo[l];
            let parent = &mut hi[0];
            while parent.or.len() < full {
                let b = parent.or.len();
                let mut o = 0u8;
                let mut a = 0xFFu8;
                for k in b * FAN..(b + 1) * FAN {
                    o |= child.or[k];
                    a &= child.and[k];
                }
                parent.or.push(o);
                parent.and.push(a);
            }
            l += 1;
        }
    }

    /// Recompute the whole pyramid (after editing `samples` in place).
    pub fn rebuild_summary(&mut self) {
        self.levels.clear();
        self.update_summary();
    }

    /// OR and AND of `samples[s..e]`. An empty range gives `(0, 0xFF)`,
    /// which no real data can produce (AND bits are always a subset of OR
    /// bits), so callers can treat it as "no data".
    pub fn range(&self, s: usize, e: usize) -> (u8, u8) {
        let e = e.min(self.samples.len());
        let mut o = 0u8;
        let mut a = 0xFFu8;
        let mut i = s;
        while i < e {
            let mut best: Option<(usize, usize)> = None; // (level, size)
            for (li, lev) in self.levels.iter().enumerate() {
                if i % lev.size != 0 || i + lev.size > e || i / lev.size >= lev.or.len() {
                    break;
                }
                best = Some((li, lev.size));
            }
            match best {
                Some((li, size)) => {
                    let b = i / size;
                    o |= self.levels[li].or[b];
                    a &= self.levels[li].and[b];
                    i += size;
                }
                None => {
                    let v = self.samples[i];
                    o |= v;
                    a &= v;
                    i += 1;
                }
            }
        }
        (o, a)
    }

    /// First index `>= from` whose masked value differs from `value`.
    pub fn find_change(&self, mask: u8, value: u8, from: usize) -> Option<usize> {
        let n = self.samples.len();
        let value = value & mask;
        let mut i = from;
        while i < n {
            let summarised = self.levels.first().map_or(0, |l| l.or.len());
            if i % BASE != 0 || i / BASE >= summarised {
                if self.samples[i] & mask != value {
                    return Some(i);
                }
                i += 1;
                continue;
            }
            let mut skip = 0;
            for lev in &self.levels {
                if i % lev.size != 0 {
                    break;
                }
                let b = i / lev.size;
                if b >= lev.or.len() {
                    break;
                }
                let (bo, ba) = (lev.or[b] & mask, lev.and[b] & mask);
                if bo == ba && ba == value {
                    skip = lev.size;
                } else {
                    break;
                }
            }
            if skip == 0 {
                let end = (i + BASE).min(n);
                for j in i..end {
                    if self.samples[j] & mask != value {
                        return Some(j);
                    }
                }
                i = end;
            } else {
                i += skip;
            }
        }
        None
    }

    /// Last index `< before` whose masked value differs from `value`.
    pub fn find_change_rev(&self, mask: u8, value: u8, before: usize) -> Option<usize> {
        let value = value & mask;
        let mut i = before.min(self.samples.len());
        while i > 0 {
            let summarised = self.levels.first().map_or(0, |l| l.or.len());
            if i % BASE != 0 || i / BASE > summarised {
                let j = i - 1;
                if self.samples[j] & mask != value {
                    return Some(j);
                }
                i = j;
                continue;
            }
            let mut skip = 0;
            for lev in &self.levels {
                if i % lev.size != 0 {
                    break;
                }
                let b = i / lev.size - 1;
                if b >= lev.or.len() {
                    break;
                }
                let (bo, ba) = (lev.or[b] & mask, lev.and[b] & mask);
                if bo == ba && ba == value {
                    skip = lev.size;
                } else {
                    break;
                }
            }
            if skip == 0 {
                let start = i - BASE;
                for j in (start..i).rev() {
                    if self.samples[j] & mask != value {
                        return Some(j);
                    }
                }
                i = start;
            } else {
                i -= skip;
            }
        }
        None
    }

    /// Per-pixel summary for the waveform view. Column `c` covers samples
    /// `[start + c*spp, start + (c+1)*spp)`; when that range holds no whole
    /// sample (zoomed in past one sample per pixel) the sample under the
    /// column's left edge is used. Writes `(or, and)` pairs into `out`.
    pub fn columns(&self, start: f64, spp: f64, out: &mut [u8]) {
        let n = self.samples.len();
        for (c, pair) in out.chunks_exact_mut(2).enumerate() {
            let a = start + c as f64 * spp;
            let b = a + spp;
            let (o, x) = if a < 0.0 || a >= n as f64 {
                (0, 0xFF)
            } else {
                let s = a as usize;
                let e = (b.ceil() as usize).max(s + 1).min(n);
                self.range(s, e)
            };
            pair[0] = o;
            pair[1] = x;
        }
    }

    /// Level of `ch` at sample `i` (false past the end).
    #[inline]
    pub fn bit(&self, i: usize, ch: u8) -> bool {
        self.samples.get(i).is_some_and(|v| v & (1 << ch) != 0)
    }
}

fn fold(chunk: &[u8]) -> (u8, u8) {
    let mut o = 0u64;
    let mut a = !0u64;
    for w in chunk.chunks_exact(8) {
        let v = u64::from_le_bytes(w.try_into().unwrap());
        o |= v;
        a &= v;
    }
    let ob = o.to_le_bytes().iter().fold(0u8, |x, y| x | y);
    let ab = a.to_le_bytes().iter().fold(0xFFu8, |x, y| x & y);
    (ob, ab)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Small deterministic PRNG so tests need no dependencies.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            self.0 >> 33
        }
    }

    /// Mostly-constant data with occasional runs of changes, so both the
    /// skip path and the raw path get exercised.
    fn sparse(n: usize, seed: u64) -> Vec<u8> {
        let mut r = Lcg(seed);
        let mut v = Vec::with_capacity(n);
        let mut cur = 0u8;
        while v.len() < n {
            let run = (r.next() % 3000) as usize + 1;
            for _ in 0..run.min(n - v.len()) {
                v.push(cur);
            }
            cur ^= 1 << (r.next() % 8);
        }
        v
    }

    fn naive_range(v: &[u8], s: usize, e: usize) -> (u8, u8) {
        let e = e.min(v.len());
        v[s.min(e)..e].iter().fold((0, 0xFF), |(o, a), &x| (o | x, a & x))
    }

    #[test]
    fn range_matches_naive() {
        let v = sparse(300_000, 1);
        let c = Capture::from_samples(v.clone(), 1e6);
        let mut r = Lcg(7);
        for _ in 0..2000 {
            let s = (r.next() as usize) % v.len();
            let e = s + (r.next() as usize) % 100_000;
            assert_eq!(c.range(s, e), naive_range(&v, s, e), "range {s}..{e}");
        }
    }

    #[test]
    fn find_change_matches_naive() {
        let v = sparse(200_000, 2);
        let c = Capture::from_samples(v.clone(), 1e6);
        let mut r = Lcg(9);
        for _ in 0..3000 {
            let mask = (r.next() & 0xFF) as u8 | 1;
            let from = (r.next() as usize) % v.len();
            let value = v[from] & mask;
            let want = (from..v.len()).find(|&i| v[i] & mask != value);
            assert_eq!(c.find_change(mask, value, from), want, "fwd mask {mask:#x} from {from}");
            let want_rev = (0..from).rev().find(|&i| v[i] & mask != value);
            assert_eq!(c.find_change_rev(mask, value, from), want_rev, "rev mask {mask:#x} from {from}");
        }
    }

    #[test]
    fn incremental_summary_equals_bulk() {
        let v = sparse(100_003, 3);
        let bulk = Capture::from_samples(v.clone(), 1e6);
        let mut inc = Capture::new(1e6);
        let mut r = Lcg(5);
        let mut i = 0;
        while i < v.len() {
            let step = ((r.next() % 5000) as usize + 1).min(v.len() - i);
            inc.extend(&v[i..i + step]);
            i += step;
        }
        for (a, b) in bulk.levels.iter().zip(&inc.levels) {
            assert_eq!(a.or, b.or);
            assert_eq!(a.and, b.and);
        }
        assert_eq!(bulk.levels.len(), inc.levels.len());
    }

    #[test]
    fn columns_flag_empty_and_transition() {
        let mut v = vec![0u8; 1000];
        v[500..].fill(1);
        let c = Capture::from_samples(v, 1e6);
        let mut out = vec![0u8; 2 * 4];
        c.columns(0.0, 400.0, &mut out); // [0,400) [400,800) [800,1200) [1200,1600)
        assert_eq!(&out[0..2], &[0, 0]); // all low
        assert_eq!(&out[2..4], &[1, 0]); // transition
        assert_eq!(&out[4..6], &[1, 1]); // all high (clipped at the end)
        assert_eq!(&out[6..8], &[0, 0xFF]); // past the end: no data
    }
}

//! SPI decoder. Rows: 0 MOSI, 1 MISO, 2 transfers (CS active spans).

use crate::ann::{self, Ann};
use crate::capture::Capture;

#[derive(Clone, Copy, Debug)]
pub struct SpiCfg {
    pub clk: u8,
    pub mosi: Option<u8>,
    pub miso: Option<u8>,
    pub cs: Option<u8>,
    pub cpol: bool,
    pub cpha: bool,
    pub msb_first: bool,
    /// Word size, 1..=32.
    pub bits: u8,
    pub cs_active_high: bool,
}

impl SpiCfg {
    pub fn mode0(clk: u8, mosi: u8, miso: u8, cs: u8) -> Self {
        SpiCfg {
            clk,
            mosi: Some(mosi),
            miso: Some(miso),
            cs: Some(cs),
            cpol: false,
            cpha: false,
            msb_first: true,
            bits: 8,
            cs_active_high: false,
        }
    }
}

pub fn decode(cap: &Capture, cfg: &SpiCfg) -> Vec<Ann> {
    let mut out = Vec::new();
    if cap.is_empty() {
        return out;
    }
    let clk = 1u8 << cfg.clk;
    let csm = cfg.cs.map_or(0, |c| 1u8 << c);
    let mask = clk | csm;
    let bits = cfg.bits.clamp(1, 32) as u32;
    // Modes 0 and 3 sample on the rising edge, modes 1 and 2 on the falling edge.
    let sample_rising = cfg.cpol == cfg.cpha;
    let cs_on = |v: u8| csm == 0 || ((v & csm != 0) == cfg.cs_active_high);

    let mut prev = cap.samples[0] & mask;
    let mut active = cs_on(prev);
    let mut cs_start = 0;
    let (mut n, mut vo, mut vi, mut word_start) = (0u32, 0u32, 0u32, 0usize);
    let mut pos = 0;

    let push_bit = |v: &mut u32, n: u32, b: bool| {
        if cfg.msb_first {
            *v = (*v << 1) | u32::from(b);
        } else {
            *v |= u32::from(b) << n;
        }
    };

    while let Some(j) = cap.find_change(mask, prev, pos) {
        let cur = cap.samples[j] & mask;
        let now_active = cs_on(cur);
        if now_active != active {
            if now_active {
                cs_start = j;
            } else if csm != 0 {
                out.push(Ann::new(cs_start, j, ann::SPI_TRANSFER, 0, 2));
            }
            active = now_active;
            n = 0;
            vo = 0;
            vi = 0;
        }
        let (cp, cc) = (prev & clk != 0, cur & clk != 0);
        if active && cp != cc && cc == sample_rising {
            if n == 0 {
                word_start = j;
            }
            if let Some(m) = cfg.mosi {
                push_bit(&mut vo, n, cap.bit(j, m));
            }
            if let Some(m) = cfg.miso {
                push_bit(&mut vi, n, cap.bit(j, m));
            }
            n += 1;
            if n == bits {
                if cfg.mosi.is_some() {
                    out.push(Ann::new(word_start, j + 1, ann::SPI_MOSI, vo, 0));
                }
                if cfg.miso.is_some() {
                    out.push(Ann::new(word_start, j + 1, ann::SPI_MISO, vi, 1));
                }
                n = 0;
                vo = 0;
                vi = 0;
            }
        }
        prev = cur;
        pos = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::{self, Tracks};

    #[test]
    fn mode0_jedec_id() {
        let cap = demo::demo_capture();
        let cfg = SpiCfg::mode0(demo::SPI_CLK, demo::SPI_MOSI, demo::SPI_MISO, demo::SPI_CS);
        let anns = decode(&cap, &cfg);
        let mosi: Vec<u32> = anns.iter().filter(|a| a.kind == ann::SPI_MOSI).map(|a| a.value).collect();
        let miso: Vec<u32> = anns.iter().filter(|a| a.kind == ann::SPI_MISO).map(|a| a.value).collect();
        let xfers = anns.iter().filter(|a| a.kind == ann::SPI_TRANSFER).count();
        assert_eq!(xfers, 5);
        assert_eq!(&mosi[..4], &[0x9F, 0, 0, 0]);
        assert_eq!(&miso[..4], &[0xFF, 0xEF, 0x40, 0x18]);
        assert_eq!(mosi.len(), 20);
    }

    #[test]
    fn lsb_first_and_no_cs() {
        let mut t = Tracks::new(10e6);
        t.set_initial(3, true);
        let end = t.spi_transfer([0, 1, 2, 3], 5e-6, 1e-6, &[0x01, 0x80], &[0x00, 0x00]);
        let cap = t.render(end + 5e-6);
        let cfg = SpiCfg {
            cs: None,
            msb_first: false,
            miso: None,
            ..SpiCfg::mode0(0, 1, 2, 3)
        };
        let vals: Vec<u32> = decode(&cap, &cfg).iter().map(|a| a.value).collect();
        assert_eq!(vals, vec![0x80, 0x01]);
    }
}

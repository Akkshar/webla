//! Synthetic signal builder. Used for the "try it without hardware" demo
//! capture and as the ground truth in decoder tests.

use crate::capture::Capture;
use crate::uart::Parity;

pub struct Tracks {
    sr: f64,
    initial: [bool; 8],
    edges: [Vec<(f64, bool)>; 8],
}

impl Tracks {
    pub fn new(sr: f64) -> Self {
        Tracks {
            sr,
            initial: [false; 8],
            edges: Default::default(),
        }
    }

    pub fn set_initial(&mut self, ch: u8, level: bool) {
        self.initial[ch as usize] = level;
    }

    /// Drive `ch` to `level` from time `t` (seconds) onwards.
    pub fn set(&mut self, ch: u8, t: f64, level: bool) {
        self.edges[ch as usize].push((t, level));
    }

    /// One UART frame starting at `t`; returns the time the stop bit ends.
    pub fn uart_byte(&mut self, ch: u8, t: f64, baud: f64, byte: u8, parity: Parity, stop: u8) -> f64 {
        let b = 1.0 / baud;
        let mut at = t;
        self.set(ch, at, false);
        at += b;
        for i in 0..8 {
            self.set(ch, at, byte >> i & 1 == 1);
            at += b;
        }
        let ones = byte.count_ones();
        match parity {
            Parity::None => {}
            Parity::Even => {
                self.set(ch, at, ones % 2 == 1);
                at += b;
            }
            Parity::Odd => {
                self.set(ch, at, ones % 2 == 0);
                at += b;
            }
        }
        self.set(ch, at, true);
        at + b * stop as f64
    }

    pub fn uart_str(&mut self, ch: u8, t: f64, baud: f64, s: &[u8]) -> f64 {
        let mut at = t;
        for &c in s {
            at = self.uart_byte(ch, at, baud, c, Parity::None, 1) + 0.5 / baud;
        }
        at
    }

    /// I²C START from idle (both lines high). `q` is a quarter bit period.
    pub fn i2c_start(&mut self, scl: u8, sda: u8, t: f64, q: f64) -> f64 {
        self.set(sda, t, false);
        self.set(scl, t + 2.0 * q, false);
        t + 3.0 * q
    }

    /// Repeated START; SCL is low on entry.
    pub fn i2c_restart(&mut self, scl: u8, sda: u8, t: f64, q: f64) -> f64 {
        self.set(sda, t, true);
        self.set(scl, t + q, true);
        self.set(sda, t + 2.0 * q, false);
        self.set(scl, t + 3.0 * q, false);
        t + 4.0 * q
    }

    /// Eight data bits MSB first plus the ninth (ACK) bit. `ack` drives SDA
    /// low during the ninth clock. SCL is low on entry and exit.
    pub fn i2c_byte(&mut self, scl: u8, sda: u8, t: f64, q: f64, byte: u8, ack: bool) -> f64 {
        let mut at = t;
        for i in (0..8).rev() {
            self.set(sda, at, byte >> i & 1 == 1);
            self.set(scl, at + q, true);
            self.set(scl, at + 3.0 * q, false);
            at += 4.0 * q;
        }
        self.set(sda, at, !ack);
        self.set(scl, at + q, true);
        self.set(scl, at + 3.0 * q, false);
        at + 4.0 * q
    }

    pub fn i2c_stop(&mut self, scl: u8, sda: u8, t: f64, q: f64) -> f64 {
        self.set(sda, t, false);
        self.set(scl, t + q, true);
        self.set(sda, t + 2.0 * q, true);
        t + 3.0 * q
    }

    /// SPI mode 0, MSB first: CS low, clock out `tx` while the device
    /// answers `rx`, CS high. CLK idles low, CS idles high.
    #[allow(clippy::too_many_arguments)]
    pub fn spi_transfer(&mut self, pins: [u8; 4], t: f64, half: f64, tx: &[u8], rx: &[u8]) -> f64 {
        let [clk, mosi, miso, cs] = pins;
        let mut at = t;
        self.set(cs, at, false);
        at += half;
        for (&a, &b) in tx.iter().zip(rx) {
            for i in (0..8).rev() {
                self.set(mosi, at, a >> i & 1 == 1);
                self.set(miso, at, b >> i & 1 == 1);
                at += half;
                self.set(clk, at, true);
                at += half;
                self.set(clk, at, false);
            }
        }
        at += half;
        self.set(cs, at, true);
        at + half
    }

    pub fn pwm(&mut self, ch: u8, t0: f64, t1: f64, freq: f64, duty: f64) {
        let p = 1.0 / freq;
        let mut t = t0;
        while t < t1 {
            self.set(ch, t, true);
            self.set(ch, t + duty * p, false);
            t += p;
        }
    }

    pub fn render(&self, duration: f64) -> Capture {
        let n = (duration * self.sr).ceil() as usize;
        let mut samples = vec![0u8; n];
        for ch in 0..8 {
            let mut edges = self.edges[ch].clone();
            edges.sort_by(|a, b| a.0.total_cmp(&b.0));
            let bit = 1u8 << ch;
            let mut level = self.initial[ch];
            let mut from = 0usize;
            for (t, l) in edges {
                let idx = ((t * self.sr) - 1e-9).ceil().max(0.0) as usize;
                let idx = idx.min(n);
                if level && idx > from {
                    samples[from..idx].iter_mut().for_each(|s| *s |= bit);
                }
                from = from.max(idx);
                level = l;
            }
            if level && from < n {
                samples[from..].iter_mut().for_each(|s| *s |= bit);
            }
        }
        Capture::from_samples(samples, self.sr)
    }
}

/// Channel map of the demo capture (mirrored in web/src/demo.js).
pub const UART_TX: u8 = 0;
pub const I2C_SCL: u8 = 1;
pub const I2C_SDA: u8 = 2;
pub const SPI_CLK: u8 = 3;
pub const SPI_MOSI: u8 = 4;
pub const SPI_MISO: u8 = 5;
pub const SPI_CS: u8 = 6;
pub const PWM: u8 = 7;

pub const DEMO_LINES: [&[u8]; 5] = [
    b"Hello from webla!\r\n",
    b"Decoded in Rust/WASM\r\n",
    b"No install needed\r\n",
    b"temp=23.5C ok\r\n",
    b"bye\r\n",
];

/// The capture behind the "Load demo" button: 50 ms at 8 MHz with UART
/// at 115200 baud, I²C at 100 kHz, SPI at 1 MHz and a 1 kHz PWM.
pub fn demo_capture() -> Capture {
    let sr = 8e6;
    let mut t = Tracks::new(sr);
    t.set_initial(UART_TX, true);
    t.set_initial(I2C_SCL, true);
    t.set_initial(I2C_SDA, true);
    t.set_initial(SPI_CS, true);
    let q = 2.5e-6; // 100 kHz I²C
    for (k, line) in DEMO_LINES.iter().enumerate() {
        let base = k as f64 * 10e-3;
        t.uart_str(UART_TX, base + 0.4e-3, 115200.0, line);

        // OLED-style write: 0x3C <- [0x00, 0xAF]
        let mut at = t.i2c_start(I2C_SCL, I2C_SDA, base + 3.0e-3, q);
        for b in [0x3C << 1, 0x00, 0xAF] {
            at = t.i2c_byte(I2C_SCL, I2C_SDA, at, q, b, true);
        }
        t.i2c_stop(I2C_SCL, I2C_SDA, at, q);

        // Register read: 0x68 reg 0x75 -> 0x68 (WHO_AM_I), master NAKs the byte.
        let mut at = t.i2c_start(I2C_SCL, I2C_SDA, base + 4.0e-3, q);
        at = t.i2c_byte(I2C_SCL, I2C_SDA, at, q, 0x68 << 1, true);
        at = t.i2c_byte(I2C_SCL, I2C_SDA, at, q, 0x75, true);
        at = t.i2c_restart(I2C_SCL, I2C_SDA, at, q);
        at = t.i2c_byte(I2C_SCL, I2C_SDA, at, q, (0x68 << 1) | 1, true);
        at = t.i2c_byte(I2C_SCL, I2C_SDA, at, q, 0x68, false);
        t.i2c_stop(I2C_SCL, I2C_SDA, at, q);

        // SPI flash JEDEC ID: 0x9F -> EF 40 18
        t.spi_transfer(
            [SPI_CLK, SPI_MOSI, SPI_MISO, SPI_CS],
            base + 6.5e-3,
            0.5e-6,
            &[0x9F, 0x00, 0x00, 0x00],
            &[0xFF, 0xEF, 0x40, 0x18],
        );
    }
    t.pwm(PWM, 0.0, 50e-3, 1000.0, 0.25);
    t.render(50e-3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ann;

    #[test]
    fn demo_uart_text_decodes_exactly() {
        let cap = demo_capture();
        let anns = crate::uart::decode(&cap, &crate::uart::UartCfg::new(UART_TX, 115200.0));
        let text: Vec<u8> = anns.iter().map(|a| a.value as u8).collect();
        assert!(anns.iter().all(|a| a.kind == ann::UART_DATA));
        assert_eq!(text, DEMO_LINES.concat());
        assert_eq!(crate::uart::guess_baud(&cap, UART_TX), 115200.0);
    }

    #[test]
    fn demo_i2c_transactions() {
        let cap = demo_capture();
        let anns = crate::i2c::decode(&cap, I2C_SCL, I2C_SDA);
        let addrs: Vec<(u16, u32)> = anns
            .iter()
            .filter(|a| a.kind == ann::I2C_ADDR_W || a.kind == ann::I2C_ADDR_R)
            .map(|a| (a.kind, a.value))
            .take(3)
            .collect();
        assert_eq!(addrs, vec![(ann::I2C_ADDR_W, 0x3C), (ann::I2C_ADDR_W, 0x68), (ann::I2C_ADDR_R, 0x68)]);
        assert_eq!(anns.iter().filter(|a| a.kind == ann::I2C_NAK).count(), DEMO_LINES.len());
        assert_eq!(anns.iter().filter(|a| a.kind == ann::I2C_STOP).count(), 2 * DEMO_LINES.len());
    }
}

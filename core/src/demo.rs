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

    // ---- 1-Wire (standard speed; the bus idles high) ----

    /// Reset pulse plus a device's presence reply; returns the end of the
    /// presence window.
    pub fn onewire_reset(&mut self, ch: u8, t: f64) -> f64 {
        self.set(ch, t, false);
        self.set(ch, t + 480e-6, true);
        self.set(ch, t + 510e-6, false); // device answers after 30 µs
        self.set(ch, t + 630e-6, true); // for 120 µs
        t + 960e-6
    }

    /// One 70 µs write slot.
    pub fn onewire_write_bit(&mut self, ch: u8, t: f64, one: bool) -> f64 {
        self.set(ch, t, false);
        self.set(ch, t + if one { 6e-6 } else { 60e-6 }, true);
        t + 70e-6
    }

    /// One read slot: the master pulls low for 6 µs; a device sending 0
    /// holds the line low until 30 µs.
    pub fn onewire_read_bit(&mut self, ch: u8, t: f64, one: bool) -> f64 {
        self.set(ch, t, false);
        self.set(ch, t + if one { 6e-6 } else { 30e-6 }, true);
        t + 70e-6
    }

    pub fn onewire_byte(&mut self, ch: u8, t: f64, b: u8) -> f64 {
        (0..8).fold(t, |at, i| self.onewire_write_bit(ch, at, b >> i & 1 == 1))
    }

    pub fn onewire_read_byte(&mut self, ch: u8, t: f64, b: u8) -> f64 {
        (0..8).fold(t, |at, i| self.onewire_read_bit(ch, at, b >> i & 1 == 1))
    }

    /// Reset, SKIP ROM, READ SCRATCHPAD, then the device's 9 bytes.
    pub fn onewire_read_scratchpad(&mut self, ch: u8, t: f64, pad: &[u8; 9]) -> f64 {
        let mut at = self.onewire_reset(ch, t);
        at = self.onewire_byte(ch, at, crate::onewire::CMD_SKIP_ROM);
        at = self.onewire_byte(ch, at, crate::onewire::FN_READ_SCRATCHPAD);
        for &b in pad {
            at = self.onewire_read_byte(ch, at, b);
        }
        at
    }

    // ---- WS2812 (800 kHz, idles low) ----

    /// One frame of LEDs given as 0xRRGGBB; returns the end of the last bit.
    pub fn ws2812_frame(&mut self, ch: u8, t: f64, rgb: &[u32]) -> f64 {
        let mut at = t;
        for &c in rgb {
            let grb = ((c >> 8 & 0xFF) << 16) | ((c >> 16 & 0xFF) << 8) | (c & 0xFF);
            for i in (0..24).rev() {
                let one = grb >> i & 1 == 1;
                self.set(ch, at, true);
                self.set(ch, at + if one { 0.8e-6 } else { 0.4e-6 }, false);
                at += 1.25e-6;
            }
        }
        at
    }

    // ---- CAN (recessive = high) ----

    #[allow(clippy::too_many_arguments)]
    pub fn can_frame(&mut self, ch: u8, t: f64, bitrate: f64, id: u32, ext: bool, rtr: bool, data: &[u8], ack: bool) -> f64 {
        self.can_frame_with(ch, t, bitrate, id, ext, rtr, data, ack, usize::MAX)
    }

    /// As `can_frame`, flipping CRC bit `corrupt_crc_bit` (usize::MAX: none).
    #[allow(clippy::too_many_arguments)]
    pub fn can_frame_with(
        &mut self,
        ch: u8,
        t: f64,
        bitrate: f64,
        id: u32,
        ext: bool,
        rtr: bool,
        data: &[u8],
        ack: bool,
        corrupt_crc_bit: usize,
    ) -> f64 {
        let mut bits = vec![false]; // SOF
        let push = |bits: &mut Vec<bool>, v: u32, n: u32| bits.extend((0..n).rev().map(|i| v >> i & 1 == 1));
        if ext {
            push(&mut bits, id >> 18 & 0x7FF, 11);
            bits.extend([true, true]); // SRR, IDE
            push(&mut bits, id & 0x3FFFF, 18);
            bits.extend([rtr, false, false]); // RTR, r1, r0
        } else {
            push(&mut bits, id & 0x7FF, 11);
            bits.extend([rtr, false, false]); // RTR, IDE, r0
        }
        push(&mut bits, data.len().min(8) as u32, 4);
        if !rtr {
            for &b in data.iter().take(8) {
                push(&mut bits, b as u32, 8);
            }
        }
        let crc = crate::can::crc15(bits.iter().copied());
        let first_crc = bits.len();
        push(&mut bits, crc as u32, 15);
        if corrupt_crc_bit < 15 {
            bits[first_crc + corrupt_crc_bit] ^= true;
        }
        // Bit stuffing over SOF..CRC.
        let mut wire = Vec::with_capacity(bits.len() + bits.len() / 4);
        let (mut run, mut last) = (0, !bits[0]);
        for b in bits {
            wire.push(b);
            if b == last {
                run += 1;
            } else {
                last = b;
                run = 1;
            }
            if run == 5 {
                wire.push(!b);
                last = !b;
                run = 1;
            }
        }
        wire.push(true); // CRC delimiter
        wire.push(!ack); // ACK slot: a receiver drives it dominant
        wire.extend([true; 1 + 7 + 3]); // ACK delimiter, EOF, intermission
        let bit = 1.0 / bitrate;
        for (k, &b) in wire.iter().enumerate() {
            self.set(ch, t + k as f64 * bit, b);
        }
        t + wire.len() as f64 * bit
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

/// DS18B20 scratchpad for a temperature, with its real CRC.
pub fn ds18b20_scratchpad(temp_c: f64) -> [u8; 9] {
    let raw = (temp_c * 16.0).round() as i16;
    let [lsb, msb] = raw.to_le_bytes();
    let mut pad = [lsb, msb, 0x4B, 0x46, 0x7F, 0xFF, 0x0C, 0x10, 0];
    pad[8] = crate::onewire::crc8(&pad[..8]);
    pad
}

/// Channel map of the sensors demo (mirrored in web/src/app.js).
pub const S_ONEWIRE: u8 = 0;
pub const S_WS2812: u8 = 1;
pub const S_CAN: u8 = 2;
pub const S_BUTTON: u8 = 3;

/// The second demo: a DS18B20 being read, a WS2812 strip being animated,
/// CAN traffic at 500 kbit/s, and a bouncing push button. 40 ms at 8 MHz.
pub fn demo_sensors() -> Capture {
    let sr = 8e6;
    let mut t = Tracks::new(sr);
    t.set_initial(S_ONEWIRE, true);
    t.set_initial(S_CAN, true);
    t.set_initial(S_BUTTON, true);

    // 1-Wire: convert, then read 23.5 °C.
    let mut at = t.onewire_reset(S_ONEWIRE, 0.3e-3);
    at = t.onewire_byte(S_ONEWIRE, at, crate::onewire::CMD_SKIP_ROM);
    at = t.onewire_byte(S_ONEWIRE, at, 0x44); // Convert T
    t.onewire_read_scratchpad(S_ONEWIRE, at + 2e-3, &ds18b20_scratchpad(23.5));

    // WS2812: an 8-LED rainbow that rotates every 5 ms.
    let rainbow = [0xFF0000, 0xFF7F00, 0xFFFF00, 0x00FF00, 0x00FFFF, 0x0000FF, 0x7F00FF, 0xFF00FF];
    for k in 0..8 {
        let frame: Vec<u32> = (0..8).map(|i| rainbow[(i + k) % 8]).collect();
        t.ws2812_frame(S_WS2812, 0.5e-3 + k as f64 * 5e-3, &frame);
    }

    // CAN: engine speed, a 29-bit diagnostic frame, a remote request, and
    // one frame nobody acknowledges.
    let mut at = 1.0e-3;
    for k in 0..6u32 {
        let rpm = 800 + 350 * k;
        at = t.can_frame(S_CAN, at, 500e3, 0x0C0, false, false, &[(rpm >> 8) as u8, rpm as u8, 0x5A, k as u8], true) + 2.8e-3;
        at = t.can_frame(S_CAN, at, 500e3, 0x18DAF110, true, false, &[0x02, 0x10, 0x03, 0x55, 0x55, 0x55, 0x55, 0x55], true) + 1.2e-3;
    }
    at = t.can_frame(S_CAN, at, 500e3, 0x321, false, true, &[0; 2], true) + 0.3e-3;
    t.can_frame(S_CAN, at, 500e3, 0x7FF, false, false, &[0xCA, 0xFE], false);

    // A push button pressed at 12 ms with 1.2 ms of contact bounce.
    let mut b = 12e-3;
    for w in [40e-6, 90e-6, 25e-6, 160e-6, 60e-6, 300e-6] {
        t.set(S_BUTTON, b, false);
        t.set(S_BUTTON, b + w, true);
        b += w + 120e-6;
    }
    t.set(S_BUTTON, b, false);
    t.set(S_BUTTON, 30e-3, true);
    t.render(40e-3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ann;

    #[test]
    fn sensors_demo_decodes() {
        let cap = demo_sensors();
        let ow = crate::onewire::decode(&cap, S_ONEWIRE);
        let temp = ow.iter().find(|a| a.kind == ann::OW_TEMP).unwrap();
        assert_eq!(temp.value as u16 as i16, 376);
        assert!(ow.iter().any(|a| a.kind == ann::OW_CRC_OK));
        assert_eq!(ow.iter().filter(|a| a.kind == ann::OW_PRESENCE).count(), 2);

        let ws = crate::ws2812::decode(&cap, S_WS2812);
        assert_eq!(ws.iter().filter(|a| a.kind == ann::WS_LED).count(), 64);
        assert_eq!(ws.iter().find(|a| a.kind == ann::WS_LED).unwrap().value, 0xFF0000);

        let can = crate::can::decode(&cap, &crate::can::CanCfg::new(S_CAN, 500e3));
        assert_eq!(can.iter().filter(|a| a.kind == ann::CAN_CRC_OK).count(), 14);
        assert_eq!(can.iter().filter(|a| a.kind == ann::CAN_ID_EXT).count(), 6);
        assert_eq!(can.iter().filter(|a| a.kind == ann::CAN_NAK).count(), 1);
        assert!(!can.iter().any(|a| a.kind == ann::CAN_STUFF_ERR || a.kind == ann::CAN_FORM_ERR));
    }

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

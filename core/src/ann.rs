//! Decoder output. Kept `repr(C)` and 16 bytes so JavaScript can read the
//! result straight out of WASM memory with a DataView.

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ann {
    /// First sample covered.
    pub start: u32,
    /// One past the last sample covered (always > start).
    pub end: u32,
    /// Decoded value (byte, address, …); meaning depends on `kind`.
    pub value: u32,
    pub kind: u16,
    /// Display row within the decoder (0 = main).
    pub row: u16,
}

impl Ann {
    pub fn new(start: usize, end: usize, kind: u16, value: u32, row: u16) -> Self {
        let start = start as u32;
        let end = (end as u32).max(start + 1);
        Ann {
            start,
            end,
            value,
            kind,
            row,
        }
    }
}

// Kinds. JavaScript mirrors this table in web/src/kinds.js.
pub const UART_DATA: u16 = 1;
pub const UART_FRAME_ERR: u16 = 2;
pub const UART_PARITY_ERR: u16 = 3;
pub const UART_BREAK: u16 = 4;

pub const I2C_START: u16 = 10;
pub const I2C_RESTART: u16 = 11;
pub const I2C_STOP: u16 = 12;
pub const I2C_ADDR_W: u16 = 13;
pub const I2C_ADDR_R: u16 = 14;
pub const I2C_DATA: u16 = 15;
pub const I2C_ACK: u16 = 16;
pub const I2C_NAK: u16 = 17;

pub const SPI_MOSI: u16 = 20;
pub const SPI_MISO: u16 = 21;
pub const SPI_TRANSFER: u16 = 22;

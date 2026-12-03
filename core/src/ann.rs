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

pub const OW_RESET: u16 = 30;
pub const OW_PRESENCE: u16 = 31;
pub const OW_NO_PRESENCE: u16 = 32;
pub const OW_ROM_CMD: u16 = 33;
pub const OW_ROM_BYTE: u16 = 34;
pub const OW_FUNC_CMD: u16 = 35;
pub const OW_DATA: u16 = 36;
/// DS18B20 temperature: value = raw i16 (°C × 16) as u16.
pub const OW_TEMP: u16 = 37;
pub const OW_CRC_OK: u16 = 38;
/// value = the CRC the data should have had.
pub const OW_CRC_BAD: u16 = 39;

/// value = index << 24 | 0xRRGGBB.
pub const WS_LED: u16 = 40;
/// value = number of LEDs in the frame.
pub const WS_FRAME: u16 = 41;
/// value = leftover bits at the end of a frame.
pub const WS_PARTIAL: u16 = 42;

pub const CAN_ID: u16 = 50;
pub const CAN_ID_EXT: u16 = 51;
pub const CAN_RTR: u16 = 52;
pub const CAN_DLC: u16 = 53;
pub const CAN_DATA: u16 = 54;
pub const CAN_CRC_OK: u16 = 55;
/// value = the CRC the frame should have had.
pub const CAN_CRC_BAD: u16 = 56;
pub const CAN_ACK: u16 = 57;
pub const CAN_NAK: u16 = 58;
pub const CAN_STUFF_ERR: u16 = 59;
pub const CAN_FORM_ERR: u16 = 60;

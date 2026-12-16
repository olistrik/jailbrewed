//! TMP1075 temperature sensor on I2C address 0x48.

use esp_idf_svc::hal::delay::{FreeRtos, BLOCK};
use esp_idf_svc::hal::i2c::I2cDriver;

pub const ADDR: u8 = 0x48;
const TEMP: u8 = 0x00;
const CFGR: u8 = 0x01;
const DIE_ID: u8 = 0x0F;

fn read16(i2c: &mut I2cDriver, reg: u8) -> anyhow::Result<u16> {
    let mut b = [0u8; 2];
    i2c.write_read(ADDR, &[reg], &mut b, BLOCK)?;
    Ok(u16::from_be_bytes(b))
}

/// Device ID. The high byte is 0x75.
pub fn read_id(i2c: &mut I2cDriver) -> anyhow::Result<u16> {
    read16(i2c, DIE_ID)
}

/// One-shot conversion (as the stock firmware does: the sensor stays in shutdown between
/// readings). Returns °C.
pub fn read_celsius(i2c: &mut I2cDriver) -> anyhow::Result<f32> {
    i2c.write(ADDR, &[CFGR, 0x81, 0x00], BLOCK)?;
    FreeRtos::delay_ms(40);
    let raw = read16(i2c, TEMP)? as i16;
    Ok((raw >> 4) as f32 * 0.0625)
}

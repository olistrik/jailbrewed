//! LIS3DH accelerometer on I2C address 0x19, with its auxiliary ADC (ADC2 = battery).

use esp_idf_svc::hal::delay::BLOCK;
use esp_idf_svc::hal::i2c::I2cDriver;

use crate::retry;

pub const ADDR: u8 = 0x19;
pub const WHO_AM_I_VALUE: u8 = 0x33;

pub const OUT_ADC1_L: u8 = 0x08;
pub const OUT_ADC2_L: u8 = 0x0A;
pub const WHO_AM_I: u8 = 0x0F;
pub const TEMP_CFG_REG: u8 = 0x1F;
pub const CTRL_REG1: u8 = 0x20;
pub const CTRL_REG2: u8 = 0x21;
pub const CTRL_REG3: u8 = 0x22;
pub const CTRL_REG4: u8 = 0x23;
pub const CTRL_REG5: u8 = 0x24;
pub const CTRL_REG6: u8 = 0x25;
pub const REFERENCE: u8 = 0x26;
pub const OUT_X_L: u8 = 0x28;
pub const INT1_CFG: u8 = 0x30;
pub const INT1_SRC: u8 = 0x31;
pub const INT1_THS: u8 = 0x32;
pub const INT1_DURATION: u8 = 0x33;
/// Set in the register address to read several registers in one transfer.
const AUTO_INC: u8 = 0x80;

pub fn write_reg(i2c: &mut I2cDriver, reg: u8, val: u8) -> anyhow::Result<()> {
    i2c.write(ADDR, &[reg, val], BLOCK)?;
    Ok(())
}

pub fn read_regs(i2c: &mut I2cDriver, reg: u8, buf: &mut [u8]) -> anyhow::Result<()> {
    let reg = if buf.len() > 1 { reg | AUTO_INC } else { reg };
    i2c.write_read(ADDR, &[reg], buf, BLOCK)?;
    Ok(())
}

pub fn read_reg(i2c: &mut I2cDriver, reg: u8) -> anyhow::Result<u8> {
    let mut b = [0u8; 1];
    read_regs(i2c, reg, &mut b)?;
    Ok(b[0])
}

/// Writes the registers in order, each with retries.
pub fn write_regs(i2c: &mut I2cDriver, regs: &[(u8, u8)]) -> anyhow::Result<()> {
    for &(reg, val) in regs {
        retry(|| write_reg(i2c, reg, val))?;
    }
    Ok(())
}

/// Stock base setup: 25 Hz, X/Y/Z on, BDU + high resolution, ±2 g, aux ADC on (the aux ADC
/// needs BDU). Interrupts off.
pub const BASE: [(u8, u8); 7] = [
    (CTRL_REG1, 0x37),
    (CTRL_REG2, 0x00),
    (CTRL_REG3, 0x00),
    (CTRL_REG4, 0x88),
    (CTRL_REG5, 0x00),
    (CTRL_REG6, 0x00),
    (TEMP_CFG_REG, 0x80),
];

/// Base setup and the stock motion interrupt on INT1: high-pass filtered, OR of X/Y/Z high,
/// threshold 4 (64 mg), 3 samples. With a latch (LIR_INT1), so a short movement keeps INT1
/// high until INT1_SRC is read.
pub fn configure_motion_wake(i2c: &mut I2cDriver) -> anyhow::Result<()> {
    write_regs(
        i2c,
        &[
            (CTRL_REG1, 0x37),
            (CTRL_REG2, 0x31),
            (CTRL_REG3, 0x40),
            (CTRL_REG4, 0x88),
            (CTRL_REG5, 0x08),
            (TEMP_CFG_REG, 0x80),
            (INT1_THS, 0x04),
            (INT1_DURATION, 0x03),
            (INT1_CFG, 0x2A),
        ],
    )?;
    // Reading REFERENCE sets the high-pass filter to the present value.
    retry(|| read_reg(i2c, REFERENCE))?;
    Ok(())
}

/// Acceleration in mg (12 bit, 1 mg per digit in high resolution at ±2 g).
pub fn read_xyz_mg(i2c: &mut I2cDriver) -> anyhow::Result<[i16; 3]> {
    let mut b = [0u8; 6];
    retry(|| read_regs(i2c, OUT_X_L, &mut b))?;
    Ok(std::array::from_fn(|i| i16::from_le_bytes([b[2 * i], b[2 * i + 1]]) >> 4))
}

/// Average of `n` acceleration samples in mg, one per data period (25 Hz: 40 ms each).
/// Reduces noise before the tilt is computed.
pub fn read_xyz_avg(i2c: &mut I2cDriver, n: usize) -> anyhow::Result<[f32; 3]> {
    let mut sum = [0f32; 3];
    for k in 0..n {
        if k > 0 {
            esp_idf_svc::hal::delay::FreeRtos::delay_ms(40);
        }
        let v = read_xyz_mg(i2c)?;
        for i in 0..3 {
            sum[i] += v[i] as f32;
        }
    }
    Ok(sum.map(|v| v / n as f32))
}

/// Aux ADC1..3, raw 10 bit, signed. A more negative value means a higher voltage.
pub fn read_adc(i2c: &mut I2cDriver) -> anyhow::Result<[i16; 3]> {
    let mut b = [0u8; 6];
    retry(|| read_regs(i2c, OUT_ADC1_L, &mut b))?;
    Ok(std::array::from_fn(|i| i16::from_le_bytes([b[2 * i], b[2 * i + 1]]) >> 6))
}

/// Aux ADC2 (battery), raw 10 bit. Valid only while the battery divider is on.
pub fn read_adc2(i2c: &mut I2cDriver) -> anyhow::Result<i16> {
    let mut b = [0u8; 2];
    retry(|| read_regs(i2c, OUT_ADC2_L, &mut b))?;
    Ok(i16::from_le_bytes(b) >> 6)
}

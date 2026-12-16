//! The RAPT Pill "v2 metrics" BLE advertisement, as the stock firmware sends it.
//!
//! Receivers that decode it: the `rapt-ble` library (Home Assistant), and bridges such as
//! Rapt-Pill-BLE2MQTT. Layout of the manufacturer data after the company ID (big endian):
//!
//! | Bytes | Field | Encoding |
//! |---|---|---|
//! | 2 | prefix | `PT` (the company ID 0x4152 is `RA` on air) |
//! | 1 | version | 0x02 |
//! | 1 | reserved | 0x00 |
//! | 1 | gravity velocity valid | bool |
//! | 4 | gravity velocity | f32, points per day |
//! | 2 | temperature | u16, (°C + 273.15) × 128 |
//! | 4 | gravity | f32, SG × 1000 |
//! | 6 | x, y, z | i16 each, value / 16 (we send mg × 16) |
//! | 2 | battery | i16, percent × 256 |

/// Company ID in the manufacturer data: "RA".
pub const COMPANY_ID: u16 = 0x4152;

pub struct Metrics {
    pub temperature_c: f32,
    /// Specific gravity, for example 1.050. None: not known (sent as 0).
    pub gravity: Option<f32>,
    /// Points per day. None: not known.
    pub gravity_velocity: Option<f32>,
    pub xyz_mg: [i16; 3],
    pub battery_percent: f32,
}

/// The 23 bytes after the company ID.
pub fn metrics_payload(m: &Metrics) -> [u8; 23] {
    let mut b = [0u8; 23];
    b[0..2].copy_from_slice(b"PT");
    b[2] = 0x02;
    b[3] = 0x00;
    b[4] = m.gravity_velocity.is_some() as u8;
    b[5..9].copy_from_slice(&m.gravity_velocity.unwrap_or(0.0).to_be_bytes());
    let kelvin128 = ((m.temperature_c + 273.15) * 128.0).round().clamp(0.0, u16::MAX as f32) as u16;
    b[9..11].copy_from_slice(&kelvin128.to_be_bytes());
    b[11..15].copy_from_slice(&(m.gravity.unwrap_or(0.0) * 1000.0).to_be_bytes());
    for (i, v) in m.xyz_mg.iter().enumerate() {
        let raw = v.saturating_mul(16);
        b[15 + 2 * i..17 + 2 * i].copy_from_slice(&raw.to_be_bytes());
    }
    let battery = (m.battery_percent.clamp(0.0, 100.0) * 256.0).round() as i16;
    b[21..23].copy_from_slice(&battery.to_be_bytes());
    b
}

/// A complete advertisement: flags (LE general discoverable, no BR/EDR) and the manufacturer
/// data. 30 of 31 bytes.
pub fn advertisement(m: &Metrics) -> Vec<u8> {
    let mut adv = vec![0x02, 0x01, 0x06, 1 + 2 + 23, 0xFF];
    adv.extend_from_slice(&COMPANY_ID.to_le_bytes());
    adv.extend_from_slice(&metrics_payload(m));
    adv
}

//! Board support for the RAPT Pill (device type `PillG1`, ESP32-S0WD).
//! The facts behind each value are in `HARDWARE.md`.

pub mod battery;
pub mod ble;
pub mod board;
pub mod gravity;
pub mod lis3dh;
pub mod rapt;
pub mod settings;
pub mod calibration;
pub mod tmp1075;
#[cfg(feature = "wifi")]
pub mod wifi;
#[cfg(feature = "portal")]
pub mod portal;

/// Version and build time (Unix seconds). `PING` returns it, so the host can tell which
/// build runs.
pub const BUILD_ID: &str = concat!(env!("CARGO_PKG_VERSION"), "+", env!("BUILD_TIME"));

/// Program name and build ID, for example "firmware/0.1.0+1797429292".
pub fn program_id(program: &str) -> &'static str {
    Box::leak(format!("{program}/{BUILD_ID}").into_boxed_str())
}

/// Retry, because an I2C transfer can fail now and then.
pub fn retry<T>(mut f: impl FnMut() -> anyhow::Result<T>) -> anyhow::Result<T> {
    let mut last = None;
    for _ in 0..3 {
        match f() {
            Ok(v) => return Ok(v),
            Err(e) => last = Some(e),
        }
        esp_idf_svc::hal::delay::FreeRtos::delay_ms(5);
    }
    Err(last.unwrap())
}

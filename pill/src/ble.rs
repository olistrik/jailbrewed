//! Bluetooth LE (NimBLE): broadcasts. Configuration and OTA follow (ADR 0003).

use esp32_nimble::BLEDevice;

use crate::rapt::{self, Metrics};

/// Name in the scan response.
pub const NAME: &str = "jailbrewed Pill";

/// Sets the advertisement to the RAPT v2 metrics packet and starts advertising (connectable,
/// every 100 ms) if it is not running. Call again to update the values. Call
/// `stock_nvs::init` first: `BLEDevice` erases NVS on some init errors.
pub fn advertise(m: &Metrics) -> anyhow::Result<()> {
    let device = BLEDevice::take();
    let advertising = device.get_advertising();
    let mut adv = advertising.lock();
    adv.set_raw_data(&rapt::advertisement(m))?;
    if !adv.is_advertising() {
        let mut scan = vec![1 + NAME.len() as u8, 0x09];
        scan.extend_from_slice(NAME.as_bytes());
        adv.set_raw_scan_response_data(&scan)?;
        // Interval in units of 0.625 ms: 160 = 100 ms.
        adv.min_interval(160).max_interval(160);
        adv.start()?;
    }
    Ok(())
}

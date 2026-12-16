//! Bluetooth LE (NimBLE): broadcasts, and a GATT service for status, settings and commands.
//!
//! GATT service `6a627277-0100-4f6c-b5a1-2d6b3c9e0f11` ("jbrw"), all values JSON text:
//!
//! | Characteristic | UUID (`6a627277-01xx-...`) | Access | Contents |
//! |---|---|---|---|
//! | status | `0101` | read, notify | the last reading, build and slot, updated every second while connected |
//! | settings | `0102` | read, write | `Settings`; a write replaces all fields that it names |
//! | command | `0103` | write | `"stay"`, `"sleep"` or `"reboot"` |
//!
//! ADR 0003: a settings write needs USB power. Without it the write fails with ATT error
//! 0x80 (application error). Reads and the commands work without USB power.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use esp32_nimble::utilities::mutex::Mutex;
use esp32_nimble::{uuid128, BLECharacteristic, BLEDevice, NimbleProperties};
use esp_idf_svc::sys;

use crate::rapt::{self, Metrics};
use crate::{board, settings};

/// ATT application error: "USB power required" for a settings write.
pub const ERR_USB_POWER_REQUIRED: u8 = 0x80;
/// ATT application error: the settings JSON is not valid.
pub const ERR_BAD_SETTINGS: u8 = 0x81;

static CONNECTED: AtomicBool = AtomicBool::new(false);
static SLEEP_REQUEST: AtomicBool = AtomicBool::new(false);
static STATUS: OnceLock<Arc<Mutex<BLECharacteristic>>> = OnceLock::new();

/// True while a central is connected. The firmware stays awake then.
pub fn connected() -> bool {
    CONNECTED.load(Ordering::Relaxed)
}

/// True once after a `"sleep"` command.
pub fn take_sleep_request() -> bool {
    SLEEP_REQUEST.swap(false, Ordering::Relaxed)
}

fn usb_power() -> bool {
    unsafe { sys::gpio_get_level(board::CHARGER) == 0 }
}

/// Creates the GATT service. Call once, before `advertise`, after `stock_nvs::init`
/// (`BLEDevice` erases NVS on some init errors).
pub fn start_server() {
    let device = BLEDevice::take();
    let server = device.get_server();
    server.advertise_on_disconnect(true);
    server.on_connect(|_, desc| {
        CONNECTED.store(true, Ordering::Relaxed);
        log::info!("BLE: connected {:?}", desc.address());
    });
    server.on_disconnect(|_, _| {
        CONNECTED.store(false, Ordering::Relaxed);
        log::info!("BLE: disconnected");
    });

    let service = server.create_service(uuid128!("6a627277-0100-4f6c-b5a1-2d6b3c9e0f11"));

    let status = service.lock().create_characteristic(
        uuid128!("6a627277-0101-4f6c-b5a1-2d6b3c9e0f11"),
        NimbleProperties::READ | NimbleProperties::NOTIFY,
    );
    status.lock().set_value(b"{}");
    let _ = STATUS.set(status);

    let settings_chr = service.lock().create_characteristic(
        uuid128!("6a627277-0102-4f6c-b5a1-2d6b3c9e0f11"),
        NimbleProperties::READ | NimbleProperties::WRITE,
    );
    settings_chr.lock().set_value(serde_json::to_string(&settings::current()).unwrap_or_default().as_bytes());
    settings_chr.lock().on_write(|args| {
        if !usb_power() {
            log::warn!("BLE: settings write refused, no USB power");
            args.reject_with_error_code(ERR_USB_POWER_REQUIRED);
            return;
        }
        let result = merge_settings(args.recv_data()).and_then(settings::store);
        match result {
            Ok(()) => log::info!("BLE: settings stored: {:?}", settings::current()),
            Err(e) => {
                log::warn!("BLE: settings write refused: {e}");
                args.reject_with_error_code(ERR_BAD_SETTINGS);
            }
        }
    });
    // The stored value is what a read returns: keep it equal to the current settings.
    settings_chr.lock().on_read(|chr, _| {
        chr.set_value(serde_json::to_string(&settings::current()).unwrap_or_default().as_bytes());
    });

    let command = service.lock().create_characteristic(
        uuid128!("6a627277-0103-4f6c-b5a1-2d6b3c9e0f11"),
        NimbleProperties::WRITE,
    );
    command.lock().on_write(|args| match args.recv_data() {
        b"stay" => log::info!("BLE: stay"),
        b"sleep" => {
            log::info!("BLE: sleep requested");
            SLEEP_REQUEST.store(true, Ordering::Relaxed);
        }
        b"reboot" => {
            log::info!("BLE: reboot");
            unsafe { sys::esp_restart() };
        }
        other => {
            log::warn!("BLE: unknown command {:?}", String::from_utf8_lossy(other));
            args.reject_with_error_code(ERR_BAD_SETTINGS);
        }
    });
}

/// Applies the fields in `json` to the current settings.
fn merge_settings(json: &[u8]) -> Result<settings::Settings, String> {
    let mut value = serde_json::to_value(settings::current()).map_err(|e| e.to_string())?;
    let patch: serde_json::Value = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    let (Some(obj), Some(patch)) = (value.as_object_mut(), patch.as_object()) else {
        return Err("settings must be a JSON object".into());
    };
    for (k, v) in patch {
        obj.insert(k.clone(), v.clone());
    }
    serde_json::from_value(value).map_err(|e| e.to_string())
}

/// Sets the status characteristic and notifies a connected central.
pub fn set_status(json: &str) {
    if let Some(chr) = STATUS.get() {
        chr.lock().set_value(json.as_bytes()).notify();
    }
}

/// Sets the advertisement to the RAPT v2 metrics packet and starts advertising (connectable,
/// every 100 ms) if it is not running. Call again to update the values.
pub fn advertise(m: &Metrics) -> anyhow::Result<()> {
    let device = BLEDevice::take();
    let advertising = device.get_advertising();
    let mut adv = advertising.lock();
    adv.set_raw_data(&rapt::advertisement(m))?;
    if !adv.is_advertising() && !connected() {
        let name = settings::current().name;
        let mut scan = vec![1 + name.len() as u8, 0x09];
        scan.extend_from_slice(name.as_bytes());
        adv.set_raw_scan_response_data(&scan)?;
        // Interval in units of 0.625 ms: 160 = 100 ms.
        adv.min_interval(160).max_interval(160);
        adv.start()?;
    }
    Ok(())
}

//! Bluetooth LE (NimBLE): broadcasts, and a GATT service for status, settings and commands.
//!
//! GATT service `6a627277-0100-4f6c-b5a1-2d6b3c9e0f11` ("jbrw"), all values JSON text:
//!
//! | Characteristic | UUID (`6a627277-01xx-...`) | Access | Contents |
//! |---|---|---|---|
//! | status | `0101` | read, notify | the last reading, build and slot, updated every second while connected |
//! | settings | `0102` | read, write | `Settings`; a write replaces all fields that it names |
//! | command | `0103` | write | `"stay"`, `"sleep"`, `"reboot"` or `"erase_stock_secrets"` |
//! | ota_ctrl | `0201` | write, notify | firmware update control, text (see below) |
//! | ota_data | `0202` | write without response | `<offset: u32 LE><bytes>` |
//!
//! ADR 0003: a settings write and an update need USB power. Without it a settings write and
//! `begin` fail with ATT error 0x80 (application error), and a running update stops.
//! Reads and the commands work without USB power.
//!
//! Firmware update (host: `tools/jb_ble.py ota`):
//! 1. The host subscribes to `ota_ctrl` and writes `begin <size> <crc32 hex>`. The Pill
//!    erases the other app slot (several seconds) and notifies `READY <block size>`.
//! 2. The host writes one block (4096 bytes, the last one can be shorter) to `ota_data`,
//!    in packets of `<offset><bytes>`, and waits for `OK <offset>` (bytes written so far).
//!    A packet with an unexpected offset gives `RETRY <offset>`: send again from there.
//! 3. After the last block the host writes `end`. The Pill checks the CRC32 and the image,
//!    sets the new boot slot, notifies `DONE` and restarts. Errors give `ERR <text>`; the
//!    running app stays the boot app. `abort`, or the end of the connection, stops an update.
//! 4. The new app marks itself valid only when its update paths run (app rollback).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use esp32_nimble::utilities::mutex::Mutex;
use esp32_nimble::{uuid128, BLECharacteristic, BLEDevice, NimbleProperties};
use esp_idf_svc::sys;
use serial_ota::session::Session;

use crate::rapt::{self, Metrics};
use crate::{board, settings};

/// ATT application error: "USB power required" for a settings write.
pub const ERR_USB_POWER_REQUIRED: u8 = 0x80;
/// ATT application error: the settings JSON is not valid.
pub const ERR_BAD_SETTINGS: u8 = 0x81;

static CONNECTED: AtomicBool = AtomicBool::new(false);
static SLEEP_REQUEST: AtomicBool = AtomicBool::new(false);
static STATUS: OnceLock<Arc<Mutex<BLECharacteristic>>> = OnceLock::new();
static OTA_CTRL: OnceLock<Arc<Mutex<BLECharacteristic>>> = OnceLock::new();
static OTA_TX: OnceLock<std::sync::Mutex<Sender<OtaMsg>>> = OnceLock::new();

/// Block size of the BLE update: the host waits for `OK` after each block.
const OTA_BLOCK: usize = 4096;

enum OtaMsg {
    Begin(usize, u32),
    Data(Vec<u8>),
    End,
    Abort,
    Disconnected,
}

fn ota_send(msg: OtaMsg) {
    if let Some(tx) = OTA_TX.get() {
        let _ = tx.lock().unwrap().send(msg);
    }
}

fn ota_notify(text: &str) {
    log::info!("BLE OTA: {text}");
    if let Some(chr) = OTA_CTRL.get() {
        chr.lock().set_value(text.as_bytes()).notify();
    }
}

/// Runs the update in its own thread: erase and flash writes take too long for the NimBLE
/// host task.
fn ota_worker(rx: Receiver<OtaMsg>) {
    let mut session: Option<Session> = None;
    let mut block: Vec<u8> = Vec::with_capacity(OTA_BLOCK);
    let mut retry_sent = false;
    for msg in rx {
        match msg {
            OtaMsg::Begin(size, crc) => {
                session = None; // aborts an earlier update
                block.clear();
                match Session::begin(size, crc) {
                    Ok(s) => {
                        session = Some(s);
                        ota_notify(&format!("READY {OTA_BLOCK}"));
                    }
                    Err(e) => ota_notify(&format!("ERR {e}")),
                }
            }
            OtaMsg::Data(d) => {
                let Some(s) = session.as_mut() else { continue };
                if d.len() < 4 {
                    continue;
                }
                let offset = u32::from_le_bytes([d[0], d[1], d[2], d[3]]) as usize;
                if offset != s.offset() + block.len() {
                    if !retry_sent {
                        block.clear();
                        retry_sent = true;
                        ota_notify(&format!("RETRY {}", s.offset()));
                    }
                    continue;
                }
                retry_sent = false;
                block.extend_from_slice(&d[4..]);
                if block.len() >= OTA_BLOCK || s.offset() + block.len() >= s.size() {
                    if !usb_power() {
                        session = None;
                        ota_notify("ERR USB power required (ADR 0003)");
                        continue;
                    }
                    match s.write(&block) {
                        Ok(()) => {
                            block.clear();
                            ota_notify(&format!("OK {}", s.offset()));
                        }
                        Err(e) => {
                            session = None;
                            ota_notify(&format!("ERR {e}"));
                        }
                    }
                }
            }
            OtaMsg::End => match session.take() {
                None => ota_notify("ERR no update runs"),
                Some(s) => match s.finish() {
                    Ok(()) => {
                        ota_notify("DONE");
                        std::thread::sleep(Duration::from_millis(500));
                        unsafe { sys::esp_restart() };
                    }
                    Err(e) => ota_notify(&format!("ERR {e}")),
                },
            },
            OtaMsg::Abort | OtaMsg::Disconnected => {
                if session.take().is_some() {
                    log::warn!("BLE OTA: update stopped");
                }
                block.clear();
            }
        }
    }
}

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

/// Creates the GATT service. Call once, before `advertise`, after `calibration::init`
/// (`BLEDevice` erases NVS on some init errors).
pub fn start_server() {
    let device = BLEDevice::take();
    let server = device.get_server();
    server.advertise_on_disconnect(true);
    server.on_connect(|server, desc| {
        CONNECTED.store(true, Ordering::Relaxed);
        log::info!("BLE: connected {:?}", desc.address());
        // Short connection interval (7.5 to 15 ms) for fast updates; 4 s supervision timeout.
        let _ = server.update_conn_params(desc.conn_handle(), 6, 12, 0, 400);
    });
    server.on_disconnect(|_, _| {
        CONNECTED.store(false, Ordering::Relaxed);
        ota_send(OtaMsg::Disconnected);
        log::info!("BLE: disconnected");
    });

    let (tx, rx) = mpsc::channel();
    let _ = OTA_TX.set(std::sync::Mutex::new(tx));
    let _ = std::thread::Builder::new().name("ble_ota".into()).stack_size(8192).spawn(move || ota_worker(rx));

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

    add_ota_characteristics(&service);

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
        b"erase_stock_secrets" => {
            if !usb_power() {
                args.reject_with_error_code(ERR_USB_POWER_REQUIRED);
                return;
            }
            if let Err(e) = crate::calibration::erase_stock_secrets() {
                log::error!("BLE: erase_stock_secrets failed: {e}");
                args.reject_with_error_code(ERR_BAD_SETTINGS);
            }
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

fn add_ota_characteristics(service: &Arc<Mutex<esp32_nimble::BLEService>>) {
    let ctrl = service.lock().create_characteristic(
        uuid128!("6a627277-0201-4f6c-b5a1-2d6b3c9e0f11"),
        NimbleProperties::WRITE | NimbleProperties::NOTIFY,
    );
    ctrl.lock().on_write(|args| {
        let text = String::from_utf8_lossy(args.recv_data()).into_owned();
        let mut words = text.split_whitespace();
        match words.next() {
            Some("begin") => {
                if !usb_power() {
                    log::warn!("BLE OTA: refused, no USB power");
                    args.reject_with_error_code(ERR_USB_POWER_REQUIRED);
                    return;
                }
                let size = words.next().and_then(|v| v.parse().ok());
                let crc = words.next().and_then(|v| u32::from_str_radix(v, 16).ok());
                match (size, crc) {
                    (Some(size), Some(crc)) => ota_send(OtaMsg::Begin(size, crc)),
                    _ => args.reject_with_error_code(ERR_BAD_SETTINGS),
                }
            }
            Some("end") => ota_send(OtaMsg::End),
            Some("abort") => ota_send(OtaMsg::Abort),
            _ => args.reject_with_error_code(ERR_BAD_SETTINGS),
        }
    });
    let _ = OTA_CTRL.set(ctrl);

    let data = service.lock().create_characteristic(
        uuid128!("6a627277-0202-4f6c-b5a1-2d6b3c9e0f11"),
        NimbleProperties::WRITE_NO_RSP,
    );
    data.lock().on_write(|args| ota_send(OtaMsg::Data(args.recv_data().to_vec())));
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

//! User settings, stored as JSON in our own NVS namespace `jailbrewed` (key `settings`).
//! The stock namespaces are never written.

use std::sync::Mutex;

use esp_idf_svc::sys;

#[path = "settings_model.rs"]
mod model;
pub use model::*;

static CURRENT: Mutex<Option<Settings>> = Mutex::new(None);

/// The current settings. Loaded from NVS at the first call (call `calibration::init` first);
/// defaults if NVS has none or they are not valid.
pub fn current() -> Settings {
    let mut cur = CURRENT.lock().unwrap();
    cur.get_or_insert_with(|| match load() {
        Some(s) if s.validate().is_ok() => s,
        _ => Settings::default(),
    })
    .clone()
}

/// Validates, stores in NVS and makes the settings current.
pub fn store(new: Settings) -> Result<(), String> {
    new.validate()?;
    save(&new).map_err(|e| format!("NVS write failed: {e}"))?;
    *CURRENT.lock().unwrap() = Some(new);
    crate::led::signal(crate::led::Signal::Ack);
    Ok(())
}

fn load() -> Option<Settings> {
    let mut handle: sys::nvs_handle_t = 0;
    let mut buf = [0u8; 1024];
    let mut len = buf.len();
    unsafe {
        if sys::nvs_open(c"jailbrewed".as_ptr(), sys::nvs_open_mode_t_NVS_READONLY, &mut handle) != sys::ESP_OK {
            return None;
        }
        let r = sys::nvs_get_str(handle, c"settings".as_ptr(), buf.as_mut_ptr().cast(), &mut len);
        sys::nvs_close(handle);
        if r != sys::ESP_OK {
            return None;
        }
    }
    let text = std::ffi::CStr::from_bytes_until_nul(&buf).ok()?.to_str().ok()?;
    // Drop the keys that this firmware does not know (a setting that an older or newer
    // firmware stored), so the other settings stay. Writes still refuse unknown keys.
    let mut stored: serde_json::Value = serde_json::from_str(text).ok()?;
    let known = serde_json::to_value(Settings::default()).ok()?;
    stored.as_object_mut()?.retain(|k, _| known.get(k).is_some());
    serde_json::from_value(stored).ok()
}

fn save(s: &Settings) -> anyhow::Result<()> {
    let text = std::ffi::CString::new(serde_json::to_string(s)?)?;
    let mut handle: sys::nvs_handle_t = 0;
    unsafe {
        sys::esp!(sys::nvs_open(c"jailbrewed".as_ptr(), sys::nvs_open_mode_t_NVS_READWRITE, &mut handle))?;
        let r = sys::esp!(sys::nvs_set_str(handle, c"settings".as_ptr(), text.as_ptr()))
            .and_then(|_| sys::esp!(sys::nvs_commit(handle)));
        sys::nvs_close(handle);
        r?;
    }
    Ok(())
}

/// Handles the settings commands of the serial console (`serial_ota::set_app_handler`):
/// - `SETTINGS` -> `#SETTINGS <json>` (passwords masked)
/// - `SET <json object>` -> `#SET OK <json>` or `#SET ERR <text>`: the same merge and rules as
///   a BLE write.
pub fn serial_command(line: &str) -> Option<String> {
    let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
    let public = || serde_json::to_string(&current().public()).unwrap_or_default();
    match cmd {
        "SETTINGS" => Some(format!("#SETTINGS {}", public())),
        "SET" => Some(
            match serde_json::from_str(rest).map_err(|e| e.to_string()).and_then(|p| current().merged(&p)).and_then(store) {
                Ok(()) => {
                    log::info!("serial: settings stored");
                    format!("#SET OK {}", public())
                }
                Err(e) => format!("#SET ERR {e}"),
            },
        ),
        _ => None,
    }
}

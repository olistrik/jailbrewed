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
    serde_json::from_str(text).ok()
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

/// The settings from `secrets.yml` at build time, as a JSON object with only the keys in the
/// file; empty when the build had no `secrets.yml`. See `build.rs`.
const PROVISION: &str = include_str!(concat!(env!("OUT_DIR"), "/provision.json"));

/// True when this build holds settings from `secrets.yml`.
pub fn provisioned_build() -> bool {
    !PROVISION.is_empty()
}

/// Applies the `secrets.yml` settings of this build once: at the first boot of a build with
/// new values. A hash in NVS (`prov_hash`) records the applied values, so later changes over
/// BLE stay until a build with other values is flashed. Call `calibration::init` first.
pub fn provision() {
    if PROVISION.is_empty() {
        return;
    }
    // FNV-1a, 32 bit: enough to see that the values changed.
    let hash = PROVISION.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    if read_u32(c"prov_hash") == Some(hash) {
        return;
    }
    let result = serde_json::from_str(PROVISION)
        .map_err(|e| e.to_string())
        .and_then(|patch| current().merged(&patch))
        .and_then(store)
        .and_then(|()| write_u32(c"prov_hash", hash).map_err(|e| format!("NVS write failed: {e}")));
    match result {
        // Keys only: the values can be secret.
        Ok(()) => log::info!("settings: applied secrets.yml from the build"),
        Err(e) => log::error!("settings: secrets.yml from the build not applied: {e}"),
    }
}

fn read_u32(key: &std::ffi::CStr) -> Option<u32> {
    let mut handle: sys::nvs_handle_t = 0;
    let mut value = 0u32;
    unsafe {
        if sys::nvs_open(c"jailbrewed".as_ptr(), sys::nvs_open_mode_t_NVS_READONLY, &mut handle) != sys::ESP_OK {
            return None;
        }
        let r = sys::nvs_get_u32(handle, key.as_ptr(), &mut value);
        sys::nvs_close(handle);
        (r == sys::ESP_OK).then_some(value)
    }
}

fn write_u32(key: &std::ffi::CStr, value: u32) -> anyhow::Result<()> {
    let mut handle: sys::nvs_handle_t = 0;
    unsafe {
        sys::esp!(sys::nvs_open(c"jailbrewed".as_ptr(), sys::nvs_open_mode_t_NVS_READWRITE, &mut handle))?;
        let r = sys::esp!(sys::nvs_set_u32(handle, key.as_ptr(), value)).and_then(|_| sys::esp!(sys::nvs_commit(handle)));
        sys::nvs_close(handle);
        r?;
    }
    Ok(())
}

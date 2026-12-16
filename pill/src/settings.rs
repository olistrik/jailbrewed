//! User settings, stored as JSON in our own NVS namespace `jailbrewed` (key `settings`).
//! The stock namespaces are never written.

use std::sync::Mutex;

use esp_idf_svc::sys;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Deep sleep time between wakes, in seconds.
    pub sleep_s: u32,
    /// BLE name in the scan response.
    pub name: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { sleep_s: 20, name: "jailbrewed Pill".into() }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if !(10..=86_400).contains(&self.sleep_s) {
            return Err("sleep_s must be 10..=86400".into());
        }
        // The scan response holds 31 bytes: 2 for the header, so at most 29 for the name.
        if self.name.is_empty() || self.name.len() > 29 || !self.name.is_ascii() {
            return Err("name must be 1..=29 ASCII characters".into());
        }
        Ok(())
    }
}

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
    let mut buf = [0u8; 512];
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

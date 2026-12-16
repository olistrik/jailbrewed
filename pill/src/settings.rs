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
    /// Wi-Fi network for reports; empty: no Wi-Fi.
    pub wifi_ssid: String,
    /// Wi-Fi password (empty for an open network). Reads show [`PASSWORD_MASK`] instead.
    pub wifi_pass: String,
    /// Where each wake sends its report: `http://`, `https://`, `mqtt://` or `mqtts://` URL
    /// (MQTT: the path is the topic). Empty: no report over Wi-Fi.
    pub push_url: String,
}

/// What a settings read shows for a password that is set. A write of this value keeps the
/// stored password.
pub const PASSWORD_MASK: &str = "********";

impl Default for Settings {
    fn default() -> Self {
        Settings {
            sleep_s: 20,
            name: "jailbrewed Pill".into(),
            wifi_ssid: String::new(),
            wifi_pass: String::new(),
            push_url: String::new(),
        }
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
        if self.wifi_ssid.len() > 32 {
            return Err("wifi_ssid must be at most 32 bytes".into());
        }
        if !self.wifi_pass.is_empty() && !(8..=63).contains(&self.wifi_pass.len()) {
            return Err("wifi_pass must be empty or 8..=63 characters".into());
        }
        let schemes = ["http://", "https://", "mqtt://", "mqtts://"];
        if !self.push_url.is_empty() && (self.push_url.len() > 200 || !schemes.iter().any(|p| self.push_url.starts_with(p))) {
            return Err("push_url must be empty or an http(s):// or mqtt(s):// URL of at most 200 bytes".into());
        }
        Ok(())
    }

    /// The settings as a read shows them: the password masked.
    pub fn public(&self) -> Settings {
        let mut s = self.clone();
        if !s.wifi_pass.is_empty() {
            s.wifi_pass = PASSWORD_MASK.into();
        }
        s
    }

    /// True when Wi-Fi reports are configured.
    pub fn wifi_report(&self) -> bool {
        !self.wifi_ssid.is_empty() && !self.push_url.is_empty()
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

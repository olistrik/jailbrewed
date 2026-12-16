//! The settings model, without ESP-IDF code: `build.rs` also uses it, to check `secrets.yml`.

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
    /// Least time between two Wi-Fi reports, in seconds (at least 900). A wake sends a report
    /// only when this time has passed since the wake that sent the last one: the Pill still
    /// wakes and broadcasts over BLE every `sleep_s`.
    pub wifi_interval_s: u32,
    /// WPA2 password of the setup access point (`portal` feature), 8..=63 characters. Reads
    /// show [`PASSWORD_MASK`] instead.
    pub portal_pass: String,
}

/// The fields that hold a password: reads show [`PASSWORD_MASK`] instead, and a write of the
/// mask keeps the stored password.
pub const SECRET_FIELDS: [&str; 2] = ["wifi_pass", "portal_pass"];

/// What a settings read shows for a password that is set. A write of this value keeps the
/// stored password.
pub const PASSWORD_MASK: &str = "********";

/// The least `wifi_interval_s`. Grainfather, Brewfather and the RAPT data streams accept at
/// most one reading every 15 minutes, and Wi-Fi is the largest cost to the battery.
pub const MIN_WIFI_INTERVAL_S: u32 = 900;

/// The default `portal_pass`. It is public: it stops accidental joins, not an attacker.
pub const DEFAULT_PORTAL_PASS: &str = "jailbrewed";

impl Default for Settings {
    fn default() -> Self {
        Settings {
            sleep_s: 20,
            name: "jailbrewed Pill".into(),
            wifi_ssid: String::new(),
            wifi_pass: String::new(),
            push_url: String::new(),
            wifi_interval_s: MIN_WIFI_INTERVAL_S,
            portal_pass: DEFAULT_PORTAL_PASS.into(),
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
        if !(8..=63).contains(&self.portal_pass.len()) || !self.portal_pass.is_ascii() {
            return Err("portal_pass must be 8..=63 ASCII characters".into());
        }
        if !(MIN_WIFI_INTERVAL_S..=86_400).contains(&self.wifi_interval_s) {
            return Err(format!("wifi_interval_s must be {MIN_WIFI_INTERVAL_S}..=86400"));
        }
        Ok(())
    }

    /// The settings as a read shows them: the password masked.
    pub fn public(&self) -> Settings {
        let mut s = self.clone();
        for p in [&mut s.wifi_pass, &mut s.portal_pass] {
            if !p.is_empty() {
                *p = PASSWORD_MASK.into();
            }
        }
        s
    }

    /// These settings with the fields of a JSON object `patch` replaced. A password field
    /// ([`SECRET_FIELDS`]) equal to [`PASSWORD_MASK`] keeps the password. The result is not validated.
    pub fn merged(&self, patch: &serde_json::Value) -> Result<Settings, String> {
        let mut value = serde_json::to_value(self).map_err(|e| e.to_string())?;
        let (Some(obj), Some(patch)) = (value.as_object_mut(), patch.as_object()) else {
            return Err("settings must be a JSON object".into());
        };
        for (k, v) in patch {
            if SECRET_FIELDS.contains(&k.as_str()) && v.as_str() == Some(PASSWORD_MASK) {
                continue; // a read-back of the masked value: keep the stored password
            }
            obj.insert(k.clone(), v.clone());
        }
        serde_json::from_value(value).map_err(|e| e.to_string())
    }

    /// True when Wi-Fi reports are configured.
    pub fn wifi_report(&self) -> bool {
        !self.wifi_ssid.is_empty() && !self.push_url.is_empty()
    }
}

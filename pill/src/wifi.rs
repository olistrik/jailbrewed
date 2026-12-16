//! Wi-Fi reports (cargo feature `wifi`): connect, send one report, disconnect.
//!
//! The Wi-Fi driver gets no NVS partition, so ESP-IDF does not store a second copy of the
//! credentials (they live in the settings). Feature `https` adds TLS with the ESP-IDF CA
//! bundle (for `https://` and `mqtts://`), feature `mqtt` adds `mqtt://` URLs.

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, ensure};
use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::modem::Modem;
use esp_idf_svc::wifi::{AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi};

use crate::settings::Settings;

/// Connects to the configured network and sends `body` (JSON) to `push_url`.
/// Returns the time from the start of Wi-Fi to the end of the report.
pub fn report(modem: Modem<'static>, sysloop: EspSystemEventLoop, s: &Settings, body: &str) -> anyhow::Result<Duration> {
    let t0 = Instant::now();
    let mut wifi = BlockingWifi::wrap(EspWifi::new(modem, sysloop.clone(), None)?, sysloop)?;
    wifi.set_configuration(&Configuration::Client(ClientConfiguration {
        ssid: s.wifi_ssid.as_str().try_into().map_err(|_| anyhow!("wifi_ssid too long"))?,
        password: s.wifi_pass.as_str().try_into().map_err(|_| anyhow!("wifi_pass too long"))?,
        auth_method: if s.wifi_pass.is_empty() { AuthMethod::None } else { AuthMethod::WPA2Personal },
        ..Default::default()
    }))?;
    wifi.start()?;
    // The build has no ESP-IDF error names (size), so name the step and give the code.
    let step = |what: &'static str| move |e: esp_idf_svc::sys::EspError| anyhow!("{what} (ESP error {})", e.code());
    let result = wifi
        .connect()
        .map_err(step("Wi-Fi connect failed: network not found or wrong password"))
        .and_then(|_| wifi.wait_netif_up().map_err(step("no IP address from the network")))
        .and_then(|_| {
            log::info!("Wi-Fi: up after {} ms", t0.elapsed().as_millis());
            send(&s.push_url, body)
        });
    let _ = wifi.stop();
    result.map(|_| t0.elapsed())
}

fn send(url: &str, body: &str) -> anyhow::Result<()> {
    let tls = url.starts_with("https://") || url.starts_with("mqtts://");
    if tls && !cfg!(feature = "https") {
        bail!("this build has no TLS (feature `https`)");
    }
    if url.starts_with("http") {
        http_post(url, body)
    } else {
        #[cfg(feature = "mqtt")]
        return mqtt_publish(url, body);
        #[cfg(not(feature = "mqtt"))]
        bail!("this build has no MQTT (feature `mqtt`)");
    }
}

fn tls_bundle() -> Option<unsafe extern "C" fn(*mut core::ffi::c_void) -> esp_idf_svc::sys::esp_err_t> {
    #[cfg(feature = "https")]
    return Some(esp_idf_svc::sys::esp_crt_bundle_attach);
    #[cfg(not(feature = "https"))]
    None
}

fn http_post(url: &str, body: &str) -> anyhow::Result<()> {
    use esp_idf_svc::http::client::{Configuration as HttpConfig, EspHttpConnection};
    use esp_idf_svc::http::Method;

    let mut c = EspHttpConnection::new(&HttpConfig {
        timeout: Some(Duration::from_secs(10)),
        crt_bundle_attach: tls_bundle(),
        ..Default::default()
    })?;
    let len = body.len().to_string();
    let send_err = |e: esp_idf_svc::sys::EspError| anyhow!("HTTP request failed: server not reachable? (ESP error {})", e.code());
    c.initiate_request(Method::Post, url, &[("Content-Type", "application/json"), ("Content-Length", &len)]).map_err(send_err)?;
    c.write_all(body.as_bytes()).map_err(|e| anyhow!("HTTP write failed ({e:?})"))?;
    c.initiate_response().map_err(send_err)?;
    let status = c.status();
    ensure!((200..300).contains(&status), "HTTP status {status}");
    log::info!("Wi-Fi: HTTP POST done, status {status}");
    Ok(())
}

/// `mqtt[s]://[user:pass@]host[:port]/topic`: publishes `body` to `topic`, QoS 1.
#[cfg(feature = "mqtt")]
fn mqtt_publish(url: &str, body: &str) -> anyhow::Result<()> {
    use std::sync::mpsc;

    use esp_idf_svc::mqtt::client::{EspMqttClient, EventPayload, MqttClientConfiguration, QoS};

    let after_scheme = url.find("://").map(|i| i + 3).ok_or_else(|| anyhow!("bad URL"))?;
    let slash = url[after_scheme..].find('/').map(|i| i + after_scheme).ok_or_else(|| anyhow!("no topic in URL"))?;
    let (server, topic) = (&url[..slash], &url[slash + 1..]);
    ensure!(!topic.is_empty(), "no topic in URL");

    let (tx, rx) = mpsc::channel();
    let conf = MqttClientConfiguration {
        client_id: Some("jailbrewed-pill"),
        network_timeout: Duration::from_secs(10),
        crt_bundle_attach: tls_bundle(),
        ..Default::default()
    };
    let mut client = EspMqttClient::new_cb(server, &conf, move |ev| {
        let msg = match ev.payload() {
            EventPayload::Connected(_) => Some(Ok(true)),
            EventPayload::Published(_) => Some(Ok(false)),
            EventPayload::Error(e) => Some(Err(format!("{e:?}"))),
            _ => None,
        };
        if let Some(m) = msg {
            let _ = tx.send(m);
        }
    })?;
    let wait = |what: bool| -> anyhow::Result<()> {
        loop {
            match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(Ok(v)) if v == what => return Ok(()),
                Ok(Ok(_)) => continue,
                Ok(Err(e)) => bail!("MQTT: {e}"),
                Err(_) => bail!("MQTT: timeout"),
            }
        }
    };
    wait(true)?;
    client.publish(topic, QoS::AtLeastOnce, false, body.as_bytes())?;
    wait(false)?;
    log::info!("Wi-Fi: MQTT publish done");
    Ok(())
}

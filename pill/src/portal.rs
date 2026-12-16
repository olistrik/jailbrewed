//! Captive portal for the Wi-Fi settings (cargo feature `portal`).
//!
//! An open access point `jailbrewed-setup` with a DNS server that answers every name with the
//! Pill's address, and one form page. Phones then show the page on their own. The portal is
//! open to anyone in range, so the firmware runs it only in the pairing window (ADR 0004).

use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::modem::Modem;
use esp_idf_svc::http::server::{Configuration as HttpConfig, EspHttpServer};
use esp_idf_svc::http::Method;
use esp_idf_svc::io::Write;
use esp_idf_svc::wifi::{AccessPointConfiguration, AuthMethod, BlockingWifi, Configuration, EspWifi};

use crate::settings::{self, Settings};

const AP_SSID: &str = "jailbrewed-setup";

/// Runs the portal while `keep_running` returns true.
pub fn run(modem: Modem<'static>, sysloop: EspSystemEventLoop, keep_running: impl Fn() -> bool) -> anyhow::Result<()> {
    let mut wifi = BlockingWifi::wrap(EspWifi::new(modem, sysloop.clone(), None)?, sysloop)?;
    wifi.set_configuration(&Configuration::AccessPoint(AccessPointConfiguration {
        ssid: AP_SSID.try_into().unwrap(),
        auth_method: AuthMethod::None,
        channel: 1,
        max_connections: 2,
        ..Default::default()
    }))?;
    wifi.start()?;
    wifi.wait_netif_up()?;
    let ip = wifi.wifi().ap_netif().get_ip_info()?.ip;
    log::warn!("portal: access point {AP_SSID} at {ip}");

    let stop = Arc::new(AtomicBool::new(false));
    let dns_stop = stop.clone();
    let dns = std::thread::Builder::new().stack_size(4096).spawn(move || dns_server(ip, &dns_stop))?;

    let mut server = EspHttpServer::new(&HttpConfig { uri_match_wildcard: true, ..Default::default() })?;
    server.fn_handler("/", Method::Get, |req| {
        req.into_ok_response()?.write_all(page(&settings::current(), "").as_bytes())?;
        Ok::<(), anyhow::Error>(())
    })?;
    server.fn_handler("/save", Method::Post, |mut req| {
        let mut buf = [0u8; 1024];
        let mut len = 0;
        while len < buf.len() {
            let n = req.read(&mut buf[len..])?;
            if n == 0 {
                break;
            }
            len += n;
        }
        let mut new = settings::current();
        for (k, v) in form_pairs(&String::from_utf8_lossy(&buf[..len])) {
            match k.as_str() {
                "wifi_ssid" => new.wifi_ssid = v,
                "wifi_pass" if v != settings::PASSWORD_MASK => new.wifi_pass = v,
                "push_url" => new.push_url = v,
                "sleep_s" => new.sleep_s = v.parse().unwrap_or(0),
                "wifi_interval_s" => new.wifi_interval_s = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        let note = match settings::store(new) {
            Ok(()) => "Saved.".to_string(),
            Err(e) => format!("Not saved: {e}"),
        };
        req.into_ok_response()?.write_all(page(&settings::current(), &note).as_bytes())?;
        Ok::<(), anyhow::Error>(())
    })?;
    // Captive portal detection: every other URL leads to the form.
    let location = format!("http://{ip}/");
    server.fn_handler("/*", Method::Get, move |req| {
        req.into_response(302, Some("Found"), &[("Location", &location)])?;
        Ok::<(), anyhow::Error>(())
    })?;

    while keep_running() {
        std::thread::sleep(Duration::from_secs(1));
    }
    stop.store(true, Ordering::Relaxed);
    let _ = dns.join();
    drop(server);
    wifi.stop()?;
    log::info!("portal: stopped");
    Ok(())
}

/// Answers every DNS query with one A record: the portal address.
fn dns_server(ip: Ipv4Addr, stop: &AtomicBool) {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:53") else {
        log::error!("portal: DNS port not available");
        return;
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 512];
    while !stop.load(Ordering::Relaxed) {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        // Header (12 bytes) and one question; the question ends after its name, type, class.
        if n < 12 || buf[4..6] != [0, 1] {
            continue;
        }
        let mut q = 12;
        while q < n && buf[q] != 0 {
            q += buf[q] as usize + 1;
        }
        let q_end = q + 5;
        if q_end > n {
            continue;
        }
        let mut resp = Vec::with_capacity(q_end + 16);
        resp.extend_from_slice(&buf[..2]); // id
        resp.extend_from_slice(&[0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0]); // flags, counts
        resp.extend_from_slice(&buf[12..q_end]); // question
        resp.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]); // A, IN, TTL 60
        resp.extend_from_slice(&ip.octets());
        let _ = sock.send_to(&resp, from);
    }
}

fn form_pairs(body: &str) -> Vec<(String, String)> {
    body.split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (url_decode(k), url_decode(v)))
        .collect()
}

fn url_decode(s: &str) -> String {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match (hex(b[i + 1]), hex(b[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(h << 4 | l);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn page(s: &Settings, note: &str) -> String {
    let p = s.public();
    format!(
        r#"<!DOCTYPE html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>jailbrewed Pill</title>
<style>body{{font-family:sans-serif;max-width:28em;margin:1em auto;padding:0 1em}}label{{display:block;margin-top:.8em}}input{{width:100%;font-size:1em}}</style></head>
<body><h1>jailbrewed Pill</h1><p>{note}</p><form method="post" action="/save">
<label>Wi-Fi network<input name="wifi_ssid" value="{ssid}" maxlength="32"></label>
<label>Wi-Fi password<input name="wifi_pass" type="password" value="{pass}" maxlength="63"></label>
<label>Report URL (http, https, mqtt, mqtts)<input name="push_url" value="{url}" maxlength="200"></label>
<label>Seconds between readings (BLE)<input name="sleep_s" type="number" value="{sleep}" min="10" max="86400"></label>
<label>Seconds between Wi-Fi reports<input name="wifi_interval_s" type="number" value="{wifi_interval}" min="{min_wifi}" max="86400"></label>
<p><button type="submit">Save</button></p></form></body></html>"#,
        note = html_escape(note),
        ssid = html_escape(&p.wifi_ssid),
        pass = html_escape(&p.wifi_pass),
        url = html_escape(&p.push_url),
        sleep = p.sleep_s,
        wifi_interval = p.wifi_interval_s,
        min_wifi = settings::MIN_WIFI_INTERVAL_S,
    )
}

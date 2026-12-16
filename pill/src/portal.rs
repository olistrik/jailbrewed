//! Captive portal for the Wi-Fi settings (cargo feature `portal`).
//!
//! An open access point `jailbrewed-setup` with a DNS server that answers every name with the
//! Pill's address, and one form page. Phones then show the page on their own. The portal is
//! open to anyone in range, so the firmware runs it only in the pairing window (ADR 0004).

use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use esp_idf_svc::eventloop::EspSystemEventLoop;
use esp_idf_svc::hal::modem::Modem;
use esp_idf_svc::http::server::{Configuration as HttpConfig, EspHttpServer};
use esp_idf_svc::http::Method;
use esp_idf_svc::io::Write;
use esp_idf_svc::ipv4;
use esp_idf_svc::netif::{EspNetif, NetifConfiguration, NetifStack};
use esp_idf_svc::wifi::{AccessPointConfiguration, AuthMethod, BlockingWifi, Configuration, EspWifi, WifiDriver};

use crate::settings::{self, Settings};

const AP_SSID: &str = "jailbrewed-setup";

/// Counters for the BLE status while the portal runs: there is no serial console in use.
static DNS_QUERIES: AtomicU32 = AtomicU32::new(0);
static HTTP_REQUESTS: AtomicU32 = AtomicU32::new(0);
static LAST_REQUEST: Mutex<String> = Mutex::new(String::new());
/// Set when a save stored settings that configure a Wi-Fi report: the portal then stops.
static SAVED: AtomicBool = AtomicBool::new(false);

fn count_request(host: Option<&str>, uri: &str) {
    HTTP_REQUESTS.fetch_add(1, Ordering::Relaxed);
    let mut last = LAST_REQUEST.lock().unwrap();
    last.clear();
    last.push_str(host.unwrap_or("-"));
    last.push_str(&uri[..uri.len().min(64)]);
}

fn stations() -> i32 {
    let mut list: esp_idf_svc::sys::wifi_sta_list_t = Default::default();
    match unsafe { esp_idf_svc::sys::esp_wifi_ap_get_sta_list(&mut list) } {
        esp_idf_svc::sys::ESP_OK => list.num,
        _ => -1,
    }
}

/// How long the portal stays open after it starts.
const OPEN_S: u64 = 300;
/// While a phone is connected, the portal stays open longer, up to this time after it starts.
const OPEN_MAX_S: u64 = 900;

/// Runs the portal for [`OPEN_S`] (longer while a phone is connected, up to [`OPEN_MAX_S`]),
/// or until a save configures Wi-Fi reports. Returns true in that case: the caller restarts,
/// so the next boot sends a report. Start it only in the pairing window (ADR 0004).
pub fn run(modem: Modem<'static>, sysloop: EspSystemEventLoop) -> anyhow::Result<bool> {
    // The esp-idf-svc default access point offers 8.8.8.8 as the DNS server, so phones never
    // ask our DNS server and never find the portal. Offer our own address instead.
    let ap_ip = Ipv4Addr::new(192, 168, 4, 1);
    let ap_netif = EspNetif::new_with_conf(&NetifConfiguration {
        ip_configuration: Some(ipv4::Configuration::Router(ipv4::RouterConfiguration {
            subnet: ipv4::Subnet { gateway: ap_ip, mask: ipv4::Mask(24) },
            dhcp_enabled: true,
            dns: Some(ap_ip),
            secondary_dns: None,
        })),
        ..NetifConfiguration::wifi_default_router()
    })?;
    let driver = WifiDriver::new(modem, sysloop.clone(), None)?;
    let wifi = EspWifi::wrap_all(driver, EspNetif::new(NetifStack::Sta)?, ap_netif)?;
    let mut wifi = BlockingWifi::wrap(wifi, sysloop)?;
    wifi.set_configuration(&Configuration::AccessPoint(AccessPointConfiguration {
        ssid: AP_SSID.try_into().unwrap(),
        auth_method: AuthMethod::WPA2Personal,
        password: settings::current().portal_pass.as_str().try_into().map_err(|_| anyhow::anyhow!("portal_pass too long"))?,
        channel: 1,
        max_connections: 2,
        ..Default::default()
    }))?;
    wifi.start()?;
    wifi.wait_netif_up()?;
    let ip = wifi.wifi().ap_netif().get_ip_info()?.ip;
    log::warn!("portal: access point {AP_SSID} at {ip}");
    if let Err(e) = set_captive_portal_uri(wifi.wifi().ap_netif(), &format!("http://{ip}/")) {
        log::warn!("portal: DHCP captive portal option not set: {e}");
    }

    let stop = Arc::new(AtomicBool::new(false));
    let dns_stop = stop.clone();
    let dns = std::thread::Builder::new().stack_size(4096).spawn(move || dns_server(ip, &dns_stop))?;

    let mut server = EspHttpServer::new(&HttpConfig { uri_match_wildcard: true, ..Default::default() })?;
    server.fn_handler("/", Method::Get, |req| {
        count_request(req.header("Host"), req.uri());
        req.into_ok_response()?.write_all(page(&settings::current(), "").as_bytes())?;
        Ok::<(), anyhow::Error>(())
    })?;
    server.fn_handler("/save", Method::Post, |mut req| {
        count_request(req.header("Host"), req.uri());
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
            Ok(()) if settings::current().wifi_report() => {
                SAVED.store(true, Ordering::Relaxed);
                "Saved. The Pill restarts now and sends its first report.".to_string()
            }
            Ok(()) => "Saved. Fill in the Wi-Fi network and the report URL for Wi-Fi reports.".to_string(),
            Err(e) => format!("Not saved: {e}"),
        };
        req.into_ok_response()?.write_all(page(&settings::current(), &note).as_bytes())?;
        Ok::<(), anyhow::Error>(())
    })?;
    // Captive portal detection: every other URL gets the form page itself, with 200, as
    // ESPHome does. The phone checks (generate_204, hotspot-detect.html and others) then do
    // not get what they expect, and the phone shows the portal.
    server.fn_handler("/*", Method::Get, |req| {
        count_request(req.header("Host"), req.uri());
        req.into_ok_response()?.write_all(page(&settings::current(), "").as_bytes())?;
        Ok::<(), anyhow::Error>(())
    })?;

    let start = std::time::Instant::now();
    loop {
        let open_s = start.elapsed().as_secs();
        let phones = stations();
        if SAVED.load(Ordering::Relaxed) || open_s >= OPEN_MAX_S || (open_s >= OPEN_S && phones <= 0) {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
        let status = serde_json::json!({ "portal": {
            "ip": ip.to_string(),
            "stations": phones,
            "open_s": open_s,
            "dns_queries": DNS_QUERIES.load(Ordering::Relaxed),
            "http_requests": HTTP_REQUESTS.load(Ordering::Relaxed),
            "last_request": LAST_REQUEST.lock().unwrap().clone(),
        }});
        crate::ble::set_status(&status.to_string());
    }
    stop.store(true, Ordering::Relaxed);
    let _ = dns.join();
    // Time for the phone to receive the page that says so.
    let saved = SAVED.load(Ordering::Relaxed);
    if saved {
        std::thread::sleep(Duration::from_secs(2));
    }
    drop(server);
    wifi.stop()?;
    log::info!("portal: stopped");
    Ok(saved)
}

/// Puts the portal URL in the DHCP offers (option 114, RFC 8910). Android 11 and later and
/// iOS 14 and later then open the portal without a probe.
fn set_captive_portal_uri(netif: &esp_idf_svc::netif::EspNetif, uri: &str) -> anyhow::Result<()> {
    use esp_idf_svc::handle::RawHandle;
    use esp_idf_svc::sys;
    // The DHCP server keeps the pointer: the text must live as long as the server.
    let uri: &'static std::ffi::CStr = Box::leak(std::ffi::CString::new(uri)?.into_boxed_c_str());
    unsafe {
        let h = netif.handle();
        sys::esp_netif_dhcps_stop(h); // the option can only change while the server is stopped
        let r = sys::esp!(sys::esp_netif_dhcps_option(
            h,
            sys::esp_netif_dhcp_option_mode_t_ESP_NETIF_OP_SET,
            sys::esp_netif_dhcp_option_id_t_ESP_NETIF_CAPTIVEPORTAL_URI,
            uri.as_ptr() as *mut _,
            uri.to_bytes().len() as u32,
        ));
        sys::esp!(sys::esp_netif_dhcps_start(h))?;
        r?;
    }
    Ok(())
}

/// Answers every DNS query for an A record with the portal address, and other queries (such
/// as AAAA) with no record: an A record in the answer to an AAAA query is not valid.
fn dns_server(ip: Ipv4Addr, stop: &AtomicBool) {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:53") else {
        log::error!("portal: DNS port not available");
        return;
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 512];
    while !stop.load(Ordering::Relaxed) {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        DNS_QUERIES.fetch_add(1, Ordering::Relaxed);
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
        let is_a = buf[q + 1..q + 3] == [0, 1];
        let mut resp = Vec::with_capacity(q_end + 16);
        resp.extend_from_slice(&buf[..2]); // id
        resp.extend_from_slice(&[0x81, 0x80, 0, 1, 0, is_a as u8, 0, 0, 0, 0]); // flags, counts
        resp.extend_from_slice(&buf[12..q_end]); // question
        if is_a {
            resp.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]); // A, IN, TTL 60
            resp.extend_from_slice(&ip.octets());
        }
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

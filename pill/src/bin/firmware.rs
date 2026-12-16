//! Firmware for the RAPT Pill. Early state: sensors, deep sleep, serial update and BLE
//! broadcasts work. No gravity yet, no BLE configuration or OTA yet.
//!
//! Each wake cycle:
//! 1. Starts the serial update on UART0 (crate `serial-ota`, host `tools/serial_ota.py`).
//! 2. Reads the LIS3DH (X/Y/Z, aux ADC2 = battery), the TMP1075 and the USB power status.
//! 3. Broadcasts the RAPT v2 metrics packet over BLE during the wake window, and offers the
//!    GATT service for status, settings and commands (see `ble`).
//! 4. Waits `WINDOW_MS` for a serial command or a BLE connection. Either, or USB power, keeps
//!    the Pill awake (sensor line, broadcast and status update every second) until `SLEEP`
//!    (serial), the `"sleep"` command (BLE), or until the connection and USB power both end.
//! 5. Deep sleep, with wake on a timer (setting `sleep_s`) or on motion (LIS3DH INT1, ext1).
//!
//! The stock bootloader has app rollback enabled: the app marks itself valid when the update
//! path runs, or the next reset starts the previous app again.

use std::sync::atomic::Ordering;
use std::time::Duration;

use esp_idf_svc::hal::delay::FreeRtos;
use esp_idf_svc::hal::gpio::{Input, Output, PinDriver, Pull};
use esp_idf_svc::hal::i2c::{I2cConfig, I2cDriver};
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::units::Hertz;
use esp_idf_svc::sys;

use jailbrewed_pill::rapt::Metrics;
use jailbrewed_pill::gravity::{self, Expr};
use jailbrewed_pill::{battery, ble, board, led, lis3dh, program_id, retry, settings, calibration, tmp1075, BUILD_ID};
use serial_ota::{STAY_AWAKE, UPDATE_ACTIVE};

/// Time after each wake in which a serial command or a BLE connection keeps the Pill awake.
const WINDOW_MS: u32 = 3000;
/// ADC2 settles within one LIS3DH sample (40 ms at 25 Hz) after the divider turns on.
/// Wait for two samples.
/// The longest time a BLE connection keeps the Pill awake on battery, at each wake.
const BLE_AWAKE_MAX_MS: u64 = 60_000;
const DIVIDER_SETTLE_MS: u32 = 80;
/// Acceleration samples averaged for the tilt (40 ms each).
const TILT_SAMPLES: usize = 10;

/// Wake cycles since power-on. RTC slow memory keeps it in deep sleep.
#[link_section = ".rtc.data"]
static mut BOOT_COUNT: u32 = 0;
/// USB power at the last sleep start. USB power now, but not then, is a physical action that
/// opens the BLE pairing window (ADR 0004). A cold start counts as such an action.
#[link_section = ".rtc.data"]
static mut USB_AT_SLEEP: bool = false;
/// System time (s) + 1 at the start of the wake that last tried a Wi-Fi report; 0: none since
/// power-on. ESP-IDF keeps the system time in deep sleep.
#[cfg(feature = "wifi")]
#[link_section = ".rtc.data"]
static mut LAST_WIFI_WAKE: u64 = 0;

/// The result of the Wi-Fi report of this wake, for the BLE status: so a user who sets up
/// Wi-Fi with a CLI sees if it works (a plug-in sends a report at once).
#[cfg(feature = "wifi")]
static WIFI_RESULT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// System time in seconds: counts in deep sleep, starts at 0 at power-on.
#[cfg(feature = "wifi")]
fn system_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// True when this wake must send a Wi-Fi report: `interval_s` has passed since the start of
/// the wake that last tried one. Times are from wake start to wake start, so the awake time
/// only adds to the real interval. A failed report also counts: a missing network must not
/// cost a Wi-Fi start at every wake.
#[cfg(feature = "wifi")]
fn wifi_due(wake_s: u64, interval_s: u32) -> bool {
    let last = unsafe { std::ptr::addr_of!(LAST_WIFI_WAKE).read() };
    // last > wake_s + 1: the clock went back, so the interval is not known.
    last == 0 || last > wake_s + 1 || wake_s + 1 - last >= interval_s as u64
}

fn wake_reason() -> String {
    let cause = unsafe { sys::esp_sleep_get_wakeup_cause() };
    match cause {
        sys::esp_sleep_source_t_ESP_SLEEP_WAKEUP_TIMER => "timer".into(),
        sys::esp_sleep_source_t_ESP_SLEEP_WAKEUP_EXT1 => {
            format!("ext1 (GPIO mask 0x{:x})", unsafe { sys::esp_sleep_get_ext1_wakeup_status() })
        }
        sys::esp_sleep_source_t_ESP_SLEEP_WAKEUP_UNDEFINED => "reset (not a deep sleep wake)".into(),
        other => format!("other ({other})"),
    }
}

struct Reading {
    xyz_mg: [f32; 3],
    adc2: i16,
    temperature_c: Option<f32>,
    usb_power: bool,
}

fn read_sensors(i2c: &mut I2cDriver, charger: &PinDriver<'_, Input>) -> anyhow::Result<Reading> {
    Ok(Reading {
        xyz_mg: lis3dh::read_xyz_avg(i2c, TILT_SAMPLES)?,
        adc2: lis3dh::read_adc2(i2c)?,
        temperature_c: tmp1075::read_celsius(i2c).ok(),
        usb_power: charger.is_low(),
    })
}

/// Logs the reading and updates the BLE broadcast (if BLE runs).
/// The last report in the iSpindel JSON format, for the Wi-Fi report.
#[cfg_attr(not(feature = "wifi"), allow(dead_code))]
static LAST_REPORT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn report(r: &Reading, cal: &Calibration, ble_on: bool) {
    let mv = battery::millivolts(r.adc2 as f32, cal.adc_cal);
    let pct = battery::percent(mv);
    let angle = gravity::tilt_degrees(r.xyz_mg);
    let sg = cal.gravity.as_ref().and_then(|f| gravity::specific_gravity(f, angle));
    let sg_text = sg.map(|g| format!("{g:.4}")).unwrap_or_else(|| "-".into());
    let [x, y, z] = r.xyz_mg.map(|v| v.round() as i16);
    let t = r.temperature_c.map(|t| format!("{t:.2} C")).unwrap_or_else(|| "err".into());
    let usb = if r.usb_power { "on" } else { "off" };
    log::info!(
        "X = {x:5} mg, Y = {y:5} mg, Z = {z:5} mg, tilt = {angle:.2} deg, SG = {sg_text}, T = {t}, \
         ADC2 = {} ({mv} mV, {pct:.0} %), USB {usb}",
        r.adc2
    );
    // iSpindel format: Brewfather, Home Assistant, BrewSpy and others accept it.
    *LAST_REPORT.lock().unwrap() = serde_json::json!({
        "name": if ble_on { settings::current().name } else { "jailbrewed Pill".into() },
        "ID": 0,
        "angle": round2(angle),
        "temperature": r.temperature_c.map(round2),
        "temp_units": "C",
        "battery": (mv as f64 / 10.0).round() / 100.0,
        "gravity": sg.map(|g| (g as f64 * 10_000.0).round() / 10_000.0),
        // The time between Wi-Fi reports: whole sleep periods, at least `wifi_interval_s`.
        "interval": if ble_on {
            let s = settings::current();
            s.wifi_interval_s.div_ceil(s.sleep_s) * s.sleep_s
        } else {
            0
        },
    })
    .to_string();
    if ble_on {
        let status = serde_json::json!({
            "build": program_id("firmware"),
            "slot": serial_ota::running_slot(),
            "tilt": round2(angle),
            "sg": sg.map(|g| (g as f64 * 10_000.0).round() / 10_000.0),
            "temp_c": r.temperature_c.map(round2),
            "battery_mv": mv,
            "battery_pct": pct.round(),
            "usb_power": r.usb_power,
            "update_active": UPDATE_ACTIVE.load(Ordering::Relaxed),
            "pairing": ble_on && ble::pairing_open(),
            "bonds": if ble_on { ble::bond_count() } else { 0 },
            "xyz_mg": [x, y, z],
        });
        #[cfg(feature = "wifi")]
        let status = {
            let mut status = status;
            status["wifi"] = WIFI_RESULT.lock().unwrap().clone().into();
            status
        };
        ble::set_status(&status.to_string());
        let m = Metrics {
            temperature_c: r.temperature_c.unwrap_or(0.0),
            gravity: sg,
            gravity_velocity: None,
            xyz_mg: [x, y, z],
            battery_percent: pct,
        };
        if let Err(e) = ble::advertise(&m) {
            log::error!("BLE advertise failed: {e:?}");
        }
    }
}

fn round2(v: f32) -> f64 {
    (v as f64 * 100.0).round() / 100.0
}

/// Per-device calibration from the stock NVS.
struct Calibration {
    adc_cal: f32,
    gravity: Option<Expr>,
}

fn read_and_report(i2c: &mut I2cDriver, charger: &PinDriver<'_, Input>, cal: &Calibration, ble_on: bool) {
    match read_sensors(i2c, charger) {
        Ok(r) => report(&r, cal, ble_on),
        Err(e) => log::error!("sensor read failed: {e:?}"),
    }
}

fn main() -> anyhow::Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();
    #[cfg(feature = "wifi")]
    let wake_s = system_s();

    let boot = unsafe {
        let p = std::ptr::addr_of_mut!(BOOT_COUNT);
        p.write_volatile(p.read_volatile() + 1);
        p.read_volatile()
    };
    log::info!("build {BUILD_ID}, slot {}, boot {boot}, wake: {}", serial_ota::running_slot(), wake_reason());

    let p = Peripherals::take()?;

    // Serial update first: if the rest fails, the update path still works.
    let serial_ok = serial_ota::start(p.uart0, p.pins.gpio1, p.pins.gpio3, program_id("firmware"))?;

    let charger = PinDriver::input(p.pins.gpio23, Pull::Up)?;
    if let Err(e) = led::start(p.pins.gpio18, || UPDATE_ACTIVE.load(Ordering::Relaxed), ble::pairing_open) {
        log::error!("LED: {e}");
    }

    let cfg = I2cConfig::new().baudrate(Hertz(100_000)).sda_enable_pullup(true).scl_enable_pullup(true);
    let mut i2c = I2cDriver::new(p.i2c0, p.pins.gpio25, p.pins.gpio26, &cfg)?;

    match retry(|| lis3dh::read_reg(&mut i2c, lis3dh::WHO_AM_I)) {
        Ok(lis3dh::WHO_AM_I_VALUE) => {}
        Ok(id) => log::error!("LIS3DH WHO_AM_I = 0x{id:02X}, expected 0x33"),
        Err(e) => log::error!("LIS3DH WHO_AM_I failed: {e:?}"),
    }
    // INT1_SRC shows which axis moved; reading it also clears the latch.
    match retry(|| lis3dh::read_reg(&mut i2c, lis3dh::INT1_SRC)) {
        Ok(src) => log::info!("INT1_SRC = 0x{src:02X}"),
        Err(e) => log::error!("INT1_SRC read failed: {e:?}"),
    }
    if let Err(e) = lis3dh::configure_motion_wake(&mut i2c) {
        log::error!("LIS3DH setup failed: {e:?}");
    }
    let mut divider = PinDriver::output(p.pins.gpio5)?;
    divider.set_low()?;
    FreeRtos::delay_ms(DIVIDER_SETTLE_MS);

    // NVS holds the stock calibration. BLE starts only if NVS opens without an erase.
    let nvs_ok = match calibration::init() {
        Ok(()) => {
            if let Err(e) = calibration::migrate() {
                log::error!("calibration copy failed ({e}): reading the stock data");
            }
            serial_ota::set_app_handler(settings::serial_command);
            true
        }
        Err(e) => {
            log::error!("NVS init failed ({e}): BLE stays off, so that NVS is not erased");
            false
        }
    };
    let cal = Calibration {
        adc_cal: nvs_ok.then(calibration::adc_cal).flatten().unwrap_or_else(|| {
            log::warn!("no valid adc_cal in NVS, using {}", battery::DEFAULT_ADC_CAL);
            battery::DEFAULT_ADC_CAL
        }),
        gravity: match nvs_ok.then(calibration::gravity_expr).flatten() {
            None => {
                log::warn!("no gravity formula in NVS: gravity is not reported");
                None
            }
            Some(text) => gravity::parse(&text)
                .inspect(|f| {
                    let at = |a: f32| f.eval(a) / 1000.0;
                    log::info!("gravity formula: SG {:.4} at 30 deg, {:.4} at 50 deg, {:.4} at 70 deg", at(30.0), at(50.0), at(70.0));
                })
                .inspect_err(|e| log::error!("gravity formula not parsed ({e}): {text}"))
                .ok(),
        },
    };
    // USB power that appears is a physical action: it opens the pairing window (ADR 0004).
    // `usb_last` is the last USB state that the firmware has acted on, from the last sleep on.
    // RTC memory survives only a deep sleep. A power-on reset is a physical action (the
    // battery or USB was just connected). Any other reset (software, panic, watchdog,
    // brownout) is no action: an attacker who crashes the Pill must not open the window.
    #[allow(non_upper_case_globals)]
    let mut usb_last = match unsafe { sys::esp_reset_reason() } {
        sys::esp_reset_reason_t_ESP_RST_DEEPSLEEP => unsafe { std::ptr::addr_of!(USB_AT_SLEEP).read() },
        sys::esp_reset_reason_t_ESP_RST_POWERON => false,
        _ => charger.is_low(),
    };
    let mut usb_edge = |usb: bool| {
        if usb && !usb_last && nvs_ok {
            ble::open_pairing_window();
        }
        usb_last = usb;
    };
    if nvs_ok {
        log::info!("settings: {:?}", settings::current().public());
        ble::start_server();
    }
    usb_edge(charger.is_low());
    // App rollback: mark this app valid only when both update paths run. Without NVS, BLE
    // stays off on purpose, so the serial path alone counts then.
    serial_ota::confirm_running_app(serial_ok)?;
    read_and_report(&mut i2c, &charger, &cal, nvs_ok);

    #[cfg(feature = "wifi")]
    {
        let modem = p.modem;
        let sysloop = esp_idf_svc::eventloop::EspSystemEventLoop::take()?;
        let s = settings::current();
        // A boot in the pairing window follows a plug-in: the user is there. Then a report is
        // sent at once, to test the settings.
        let window = nvs_ok && ble::pairing_open();
        if nvs_ok && s.wifi_report() && !window && !wifi_due(wake_s, s.wifi_interval_s) {
            log::info!("Wi-Fi report not due: interval {} s", s.wifi_interval_s);
        } else if nvs_ok && s.wifi_report() {
            unsafe { std::ptr::addr_of_mut!(LAST_WIFI_WAKE).write(wake_s + 1) };
            let body = LAST_REPORT.lock().unwrap().clone();
            match jailbrewed_pill::wifi::report(modem, sysloop, &s, &body) {
                Ok(t) => {
                    log::info!("Wi-Fi report sent, {} ms", t.as_millis());
                    *WIFI_RESULT.lock().unwrap() = format!("sent in {} ms", t.as_millis());
                    if window {
                        led::signal(led::Signal::WifiOk);
                    }
                }
                Err(e) => {
                    log::warn!("Wi-Fi report failed: {e}");
                    *WIFI_RESULT.lock().unwrap() = format!("failed: {e}");
                    if window {
                        led::signal(led::Signal::WifiFailed);
                    }
                }
            }
        } else {
            drop(modem);
        }
    }

    // Serial window. Then stay awake while USB power is connected (the battery does not
    // matter then, and BLE stays connectable), or while a host talks to the Pill.
    let mut waited = 0;
    while waited < WINDOW_MS && !STAY_AWAKE.load(Ordering::Relaxed) && !ble::connected() && !charger.is_low() {
        FreeRtos::delay_ms(100);
        waited += 100;
    }
    usb_edge(charger.is_low());
    // On battery a BLE connection keeps the Pill awake for BLE_AWAKE_MAX_MS at most, counted
    // from the later of: the start of this loop, the end of USB power. So repeated connections
    // cannot drain the battery. A disconnect on battery ends the loop, so it cannot reset the
    // limit. A serial `STAY` has no limit (it needs physical access).
    let mut usb_logged = false;
    let mut ble_limit_logged = false;
    let mut limit_start = std::time::Instant::now();
    while charger.is_low()
        || STAY_AWAKE.load(Ordering::Relaxed)
        || UPDATE_ACTIVE.load(Ordering::Relaxed)
        || (ble::connected() && limit_start.elapsed() < Duration::from_millis(BLE_AWAKE_MAX_MS))
    {
        if charger.is_low() && !usb_logged {
            log::info!("USB power: staying awake until it is disconnected or `sleep`");
            usb_logged = true;
        }
        FreeRtos::delay_ms(1000);
        let usb = charger.is_low();
        usb_edge(usb);
        if usb {
            limit_start = std::time::Instant::now();
        }
        if ble::connected() && !usb && limit_start.elapsed() >= Duration::from_millis(BLE_AWAKE_MAX_MS) && !ble_limit_logged {
            log::warn!("BLE: connection limit on battery reached");
            ble_limit_logged = true;
        }
        if ble::take_sleep_request() {
            STAY_AWAKE.store(false, Ordering::Relaxed);
            break;
        }
        if !UPDATE_ACTIVE.load(Ordering::Relaxed) {
            read_and_report(&mut i2c, &charger, &cal, nvs_ok);
        }
    }

    // Store the state the firmware acted on, not a new read: a plug-in after the last check
    // then still counts as an event at the next wake.
    drop(usb_edge);
    unsafe { std::ptr::addr_of_mut!(USB_AT_SLEEP).write(usb_last) };
    go_to_sleep(&mut i2c, divider)
}

fn go_to_sleep(i2c: &mut I2cDriver, divider: PinDriver<'_, Output>) -> ! {
    let int1 = board::LIS3DH_INT1;
    // Clear the INT1 latch. If INT1 stays high (the Pill still moves), wait a little: a high
    // level at sleep start wakes the chip at once.
    unsafe {
        sys::gpio_set_direction(int1, sys::gpio_mode_t_GPIO_MODE_INPUT);
    }
    for _ in 0..20 {
        let _ = retry(|| lis3dh::read_reg(i2c, lis3dh::INT1_SRC));
        if unsafe { sys::gpio_get_level(int1) } == 0 {
            break;
        }
        FreeRtos::delay_ms(100);
    }
    let level = unsafe { sys::gpio_get_level(int1) };
    let sleep_s = settings::current().sleep_s as u64;

    // Battery divider off (GPIO5 floating), GPIO12 isolated as the stock firmware does.
    drop(divider);
    unsafe {
        sys::gpio_set_direction(board::BATTERY_DIVIDER, sys::gpio_mode_t_GPIO_MODE_INPUT);
        sys::gpio_set_pull_mode(board::BATTERY_DIVIDER, sys::gpio_pull_mode_t_GPIO_FLOATING);
        sys::rtc_gpio_isolate(board::ISOLATE_IN_SLEEP);
        sys::esp_sleep_enable_timer_wakeup(sleep_s * 1_000_000);
        sys::esp_sleep_enable_ext1_wakeup(1u64 << int1, sys::esp_sleep_ext1_wakeup_mode_t_ESP_EXT1_WAKEUP_ANY_HIGH);
    }
    let awake_ms = unsafe { sys::esp_timer_get_time() } / 1000;
    log::info!("deep sleep: awake {awake_ms} ms since boot, INT1 = {level}, wake in {sleep_s} s or on motion");
    FreeRtos::delay_ms(20); // let the UART send the last line
    unsafe { sys::esp_deep_sleep_start() }
}

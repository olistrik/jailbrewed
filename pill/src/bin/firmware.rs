//! Firmware for the RAPT Pill. Early state: sensors, deep sleep and serial update work;
//! no radio yet.
//!
//! Each wake cycle:
//! 1. Starts the serial update on UART0 (crate `serial-ota`, host `tools/serial_ota.py`).
//! 2. Reads the LIS3DH: X/Y/Z and aux ADC2 (battery), and the charger status.
//! 3. Waits `WINDOW_MS` for a serial command. Any command keeps the Pill awake (sensor line
//!    every second, updates possible) until `SLEEP`.
//! 4. Deep sleep, with wake on a timer (`SLEEP_S`) or on motion (LIS3DH INT1, ext1).
//!
//! The stock bootloader has app rollback enabled: the app marks itself valid when the update
//! path runs, or the next reset starts the previous app again.

use std::sync::atomic::Ordering;

use esp_idf_svc::hal::delay::FreeRtos;
use esp_idf_svc::hal::gpio::{Input, Output, PinDriver, Pull};
use esp_idf_svc::hal::i2c::{I2cConfig, I2cDriver};
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::units::Hertz;
use esp_idf_svc::sys;

use jailbrewed_pill::{board, lis3dh, program_id, retry, BUILD_ID};
use serial_ota::{STAY_AWAKE, UPDATE_ACTIVE};

/// Time after each wake in which a serial command keeps the Pill awake.
const WINDOW_MS: u32 = 3000;
/// Timer wake interval.
const SLEEP_S: u64 = 20;
/// ADC2 settles within one LIS3DH sample (40 ms at 25 Hz) after the divider turns on.
/// Wait for two samples.
const DIVIDER_SETTLE_MS: u32 = 80;

/// Wake cycles since power-on. RTC slow memory keeps it in deep sleep.
#[link_section = ".rtc.data"]
static mut BOOT_COUNT: u32 = 0;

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

fn sensor_line(i2c: &mut I2cDriver, charger: &PinDriver<'_, Input>) -> String {
    let usb = if charger.is_low() { "on" } else { "off" };
    match (lis3dh::read_xyz_mg(i2c), lis3dh::read_adc2(i2c)) {
        (Ok([x, y, z]), Ok(adc2)) => {
            format!("X = {x:5} mg, Y = {y:5} mg, Z = {z:5} mg, ADC2 = {adc2:4}, USB {usb}")
        }
        (Err(e), _) | (_, Err(e)) => format!("sensor read failed: {e:?}"),
    }
}

fn main() -> anyhow::Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let boot = unsafe {
        let p = std::ptr::addr_of_mut!(BOOT_COUNT);
        p.write_volatile(p.read_volatile() + 1);
        p.read_volatile()
    };
    log::info!("build {BUILD_ID}, slot {}, boot {boot}, wake: {}", serial_ota::running_slot(), wake_reason());

    let p = Peripherals::take()?;

    // Serial update first: if the rest fails, the update path still works.
    let update_path_ok = serial_ota::start(p.uart0, p.pins.gpio1, p.pins.gpio3, program_id("firmware"))?;
    serial_ota::confirm_running_app(update_path_ok)?;

    let charger = PinDriver::input(p.pins.gpio23, Pull::Up)?;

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
    log::info!("{}", sensor_line(&mut i2c, &charger));

    // Serial window, then stay awake while a host talks to the Pill.
    let mut waited = 0;
    while waited < WINDOW_MS && !STAY_AWAKE.load(Ordering::Relaxed) {
        FreeRtos::delay_ms(100);
        waited += 100;
    }
    while STAY_AWAKE.load(Ordering::Relaxed) || UPDATE_ACTIVE.load(Ordering::Relaxed) {
        FreeRtos::delay_ms(1000);
        if !UPDATE_ACTIVE.load(Ordering::Relaxed) {
            log::info!("{}", sensor_line(&mut i2c, &charger));
        }
    }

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

    // Battery divider off (GPIO5 floating), GPIO12 isolated as the stock firmware does.
    drop(divider);
    unsafe {
        sys::gpio_set_direction(board::BATTERY_DIVIDER, sys::gpio_mode_t_GPIO_MODE_INPUT);
        sys::gpio_set_pull_mode(board::BATTERY_DIVIDER, sys::gpio_pull_mode_t_GPIO_FLOATING);
        sys::rtc_gpio_isolate(board::ISOLATE_IN_SLEEP);
        sys::esp_sleep_enable_timer_wakeup(SLEEP_S * 1_000_000);
        sys::esp_sleep_enable_ext1_wakeup(1u64 << int1, sys::esp_sleep_ext1_wakeup_mode_t_ESP_EXT1_WAKEUP_ANY_HIGH);
    }
    let awake_ms = unsafe { sys::esp_timer_get_time() } / 1000;
    log::info!("deep sleep: awake {awake_ms} ms since boot, INT1 = {level}, wake in {SLEEP_S} s or on motion");
    FreeRtos::delay_ms(20); // let the UART send the last line
    unsafe { sys::esp_deep_sleep_start() }
}

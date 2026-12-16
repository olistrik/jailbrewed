//! probe: hardware tests for the RAPT Pill. The results are in `HARDWARE.md`.
//!
//! 1. External pull on GPIO5.
//! 2. Which of GPIO34 / GPIO35 is LIS3DH INT1 and which is INT2.
//! 3. Effect of GPIO5 on the LIS3DH aux ADC, the TMP1075 and the inputs.
//! 4. ADC2 settling after GPIO5 goes low.
//!
//! Then, every 10 s: charger status, ADC2 and temperature (for example to watch a charge).
//! The probe does not sleep and does not use the radio. It writes to flash only for a serial
//! update: send `firmware.bin` with `tools/serial_ota.py flash` to leave it.

use esp_idf_svc::hal::delay::{FreeRtos, TickType};
use esp_idf_svc::hal::i2c::{I2cConfig, I2cDriver};
use esp_idf_svc::hal::peripherals::Peripherals;
use esp_idf_svc::hal::units::Hertz;
use esp_idf_svc::sys;

use jailbrewed_pill::board::{BATTERY_DIVIDER, CHARGER, LED, LIS3DH_INT1, LIS3DH_INT2};
use jailbrewed_pill::{lis3dh, program_id, retry, tmp1075, BUILD_ID};

#[derive(Clone, Copy, PartialEq)]
enum Gpio5 {
    Float,
    PullDown,
    PullUp,
    Low,
    High,
}

impl Gpio5 {
    fn name(self) -> &'static str {
        match self {
            Gpio5::Float => "input, no pull",
            Gpio5::PullDown => "input, internal pull-down",
            Gpio5::PullUp => "input, internal pull-up",
            Gpio5::Low => "output LOW",
            Gpio5::High => "output HIGH",
        }
    }
}

fn level(pin: i32) -> i32 {
    unsafe { sys::gpio_get_level(pin) }
}

fn gpio_config(mask: u64, mode: sys::gpio_mode_t, pull_up: bool, pull_down: bool) {
    let c = sys::gpio_config_t {
        pin_bit_mask: mask,
        mode,
        pull_up_en: pull_up as sys::gpio_pullup_t,
        pull_down_en: pull_down as sys::gpio_pulldown_t,
        intr_type: sys::gpio_int_type_t_GPIO_INTR_DISABLE,
        ..Default::default()
    };
    unsafe { sys::esp!(sys::gpio_config(&c)) }.expect("gpio_config");
}

fn gpio5_set(m: Gpio5) {
    let out = matches!(m, Gpio5::Low | Gpio5::High);
    let high = (m == Gpio5::High) as u32;
    if out {
        // Set the level before the driver turns on.
        unsafe { sys::gpio_set_level(BATTERY_DIVIDER, high) };
    }
    let mode = if out { sys::gpio_mode_t_GPIO_MODE_INPUT_OUTPUT } else { sys::gpio_mode_t_GPIO_MODE_INPUT };
    gpio_config(1 << BATTERY_DIVIDER, mode, m == Gpio5::PullUp, m == Gpio5::PullDown);
    if out {
        // Weakest drive (about 5 mA): limits the current if GPIO5 is tied hard to a rail.
        unsafe {
            sys::gpio_set_drive_capability(BATTERY_DIVIDER, sys::gpio_drive_cap_t_GPIO_DRIVE_CAP_0);
            sys::gpio_set_level(BATTERY_DIVIDER, high);
        }
    }
}

fn inputs() -> String {
    format!(
        "GPIO23 (charger) = {}, GPIO34 = {}, GPIO35 = {}",
        level(CHARGER),
        level(LIS3DH_INT1),
        level(LIS3DH_INT2)
    )
}

fn i2c_scan(i2c: &mut I2cDriver) {
    let timeout = TickType::new_millis(20).ticks();
    let found: Vec<String> = (0x08u8..0x78)
        .filter(|&a| i2c.read(a, &mut [0u8; 1], timeout).is_ok())
        .map(|a| format!("0x{a:02X}"))
        .collect();
    println!("I2C scan (port 0, SDA 25, SCL 26): {}", if found.is_empty() { "nothing found".into() } else { found.join(" ") });
}

/// Base setup, as the stock firmware: 25 Hz, BDU + HR, ±2 g, aux ADC on, interrupts off.
fn lis_setup(i2c: &mut I2cDriver) -> bool {
    match retry(|| lis3dh::read_reg(i2c, lis3dh::WHO_AM_I)) {
        Ok(id) => println!("LIS3DH: WHO_AM_I = 0x{id:02X} (expect 0x33)"),
        Err(_) => {
            println!("LIS3DH: no answer at 0x{:02X}", lis3dh::ADDR);
            return false;
        }
    }
    if lis3dh::write_regs(i2c, &lis3dh::BASE).is_err() {
        println!("LIS3DH: register write failed");
        return false;
    }
    FreeRtos::delay_ms(200);
    true
}

/// Average of `n` samples of X/Y/Z (mg) and aux ADC1..3 (raw). Reads X/Y/Z each time, so
/// each read gets a new sample.
fn lis_average(i2c: &mut I2cDriver, n: usize) -> anyhow::Result<([f32; 3], [f32; 3])> {
    let (mut xyz, mut adc) = ([0f32; 3], [0f32; 3]);
    for _ in 0..n {
        let a = lis3dh::read_xyz_mg(i2c)?;
        let b = lis3dh::read_adc(i2c)?;
        for k in 0..3 {
            xyz[k] += a[k] as f32 / n as f32;
            adc[k] += b[k] as f32 / n as f32;
        }
        FreeRtos::delay_ms(45); // 25 Hz = 40 ms
    }
    Ok((xyz, adc))
}

fn tmp_report(i2c: &mut I2cDriver) -> String {
    match tmp1075::read_id(i2c) {
        Err(_) => format!("TMP1075: no answer at 0x{:02X}", tmp1075::ADDR),
        Ok(id) => match tmp1075::read_celsius(i2c) {
            Ok(t) => format!("TMP1075: ID 0x{id:04X} (expect 0x75xx), {t:.3} C"),
            Err(_) => format!("TMP1075: ID 0x{id:04X}, temperature read failed"),
        },
    }
}

fn measure(i2c: &mut I2cDriver, label: &str) {
    println!("  [{label}]");
    match lis_average(i2c, 16) {
        Ok((xyz, adc)) => {
            println!("  LIS3DH ADC1 = {:7.1}, ADC2 = {:7.1}, ADC3 = {:7.1} (raw, avg of 16)", adc[0], adc[1], adc[2]);
            println!("  LIS3DH X = {:6.0} mg, Y = {:6.0} mg, Z = {:6.0} mg", xyz[0], xyz[1], xyz[2]);
        }
        Err(_) => println!("  LIS3DH: read failed (lost power or bus?)"),
    }
    println!("  {}", tmp_report(i2c));
    println!("  {}", inputs());
}

fn test_gpio5_pull() {
    println!("\n=== Test 1: external pull on GPIO5 ===");
    let mut ones = [0; 3];
    for (i, m) in [Gpio5::Float, Gpio5::PullDown, Gpio5::PullUp].into_iter().enumerate() {
        gpio5_set(m);
        FreeRtos::delay_ms(50);
        for _ in 0..20 {
            ones[i] += level(BATTERY_DIVIDER);
            FreeRtos::delay_ms(2);
        }
        println!("  GPIO5 {:<26}: read high {:2} of 20 times", m.name(), ones[i]);
    }
    let verdict = match (ones[1], ones[2]) {
        (20, 20) => "GPIO5 is held HIGH by something stronger than the internal pull-down (~45k).",
        (0, 0) => "GPIO5 is held LOW by something stronger than the internal pull-up (~45k).",
        (0, 20) => "GPIO5 follows the internal pulls: no strong external pull.",
        _ => "Mixed result: see the raw values above.",
    };
    println!("  -> {verdict}");
}

fn test_int_mapping(i2c: &mut I2cDriver) {
    println!("\n=== Test 2: which GPIO is LIS3DH INT1 / INT2 ===");
    // Data-ready on INT1 only. While nobody reads the X/Y/Z data, DRDY stays active.
    // The polarity bit (CTRL_REG6 bit 1) flips both pins.
    let steps = [
        (0x00, 0x00, "no source, active-high: INT1 = 0, INT2 = 0"),
        (0x00, 0x02, "no source, active-low:  INT1 = 1, INT2 = 1"),
        (0x10, 0x00, "DRDY on INT1, active-high: INT1 = 1, INT2 = 0"),
        (0x10, 0x02, "DRDY on INT1, active-low:  INT1 = 0, INT2 = 1"),
    ];
    let mut r = [(0, 0); 4];
    for (i, (reg3, reg6, what)) in steps.into_iter().enumerate() {
        let _ = lis3dh::write_regs(i2c, &[(lis3dh::CTRL_REG3, reg3), (lis3dh::CTRL_REG6, reg6)]);
        FreeRtos::delay_ms(150); // several samples, no data read
        r[i] = (level(LIS3DH_INT1), level(LIS3DH_INT2));
        println!("  step {} (expect {what}): GPIO34 = {}, GPIO35 = {}", i + 1, r[i].0, r[i].1);
    }
    let _ = lis3dh::write_regs(i2c, &[(lis3dh::CTRL_REG3, 0), (lis3dh::CTRL_REG6, 0)]);

    let verdict = if r[0] != (0, 0) || r[1] != (1, 1) {
        "GPIO34/35 do not follow the LIS3DH polarity bit: they are not both LIS3DH interrupt lines."
    } else if r[2] == (1, 0) && r[3] == (0, 1) {
        "GPIO34 = LIS3DH INT1, GPIO35 = LIS3DH INT2"
    } else if r[2] == (0, 1) && r[3] == (1, 0) {
        "GPIO35 = LIS3DH INT1, GPIO34 = LIS3DH INT2"
    } else {
        "Not clear: see the raw values above."
    };
    println!("  -> {verdict}");
}

fn test_gpio5_effect(i2c: &mut I2cDriver) {
    println!("\n=== Test 3: effect of GPIO5 on the sensors ===");
    for m in [Gpio5::Float, Gpio5::Low, Gpio5::High, Gpio5::Low, Gpio5::Float] {
        gpio5_set(m);
        FreeRtos::delay_ms(300);
        lis_setup(i2c); // the LIS3DH can lose power in one of the states
        measure(i2c, m.name());
    }
    i2c_scan(i2c);
}

fn test_adc2_settling(i2c: &mut I2cDriver) {
    println!("\n=== Test 4: ADC2 settling after GPIO5 goes low ===");
    for run in 1..=3 {
        gpio5_set(Gpio5::High);
        FreeRtos::delay_ms(3000);
        let off = lis3dh::read_adc2(i2c).map(|v| v.to_string()).unwrap_or_else(|_| "err".into());
        let t0 = unsafe { sys::esp_timer_get_time() };
        gpio5_set(Gpio5::Low);
        let mut vals = Vec::new();
        for k in 0..25i64 {
            while unsafe { sys::esp_timer_get_time() } - t0 < k * 40_000 {
                FreeRtos::delay_ms(1);
            }
            vals.push(lis3dh::read_adc2(i2c).map(|v| v.to_string()).unwrap_or_else(|_| "err".into()));
        }
        println!("  run {run}: divider off: {off}; on, every 40 ms: {}", vals.join(" "));
    }
}

fn main() -> anyhow::Result<()> {
    esp_idf_svc::sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    let p = Peripherals::take()?;
    let update_path_ok = serial_ota::start(p.uart0, p.pins.gpio1, p.pins.gpio3, program_id("probe"))?;
    serial_ota::confirm_running_app(update_path_ok)?;

    // The chip revision is in the bootloader log ("chip revision: v1.0").
    let mut flash_id = 0u32;
    unsafe { sys::esp_flash_read_id(std::ptr::null_mut(), &mut flash_id) };
    println!("\n\nprobe {BUILD_ID} for RAPT Pill, slot {}", serial_ota::running_slot());
    println!("flash JEDEC ID 0x{flash_id:06X}");

    // GPIO34..39 have no internal pulls. GPIO23 with pull-up, as the stock firmware.
    gpio_config((1 << LIS3DH_INT1) | (1 << LIS3DH_INT2), sys::gpio_mode_t_GPIO_MODE_INPUT, false, false);
    gpio_config(1 << CHARGER, sys::gpio_mode_t_GPIO_MODE_INPUT, true, false);
    gpio_config(1 << LED, sys::gpio_mode_t_GPIO_MODE_OUTPUT, false, false);
    unsafe { sys::gpio_set_level(LED, 1) }; // LED off (active low)
    println!("boot: {}", inputs());

    let cfg = I2cConfig::new().baudrate(Hertz(100_000)).sda_enable_pullup(true).scl_enable_pullup(true);
    let mut i2c = I2cDriver::new(p.i2c0, p.pins.gpio25, p.pins.gpio26, &cfg)?;
    i2c_scan(&mut i2c);
    let lis_ok = lis_setup(&mut i2c);

    test_gpio5_pull();
    if lis_ok {
        test_int_mapping(&mut i2c);
    }
    test_gpio5_effect(&mut i2c);
    if lis_ok {
        test_adc2_settling(&mut i2c);
    }

    println!("\n=== Status every 10 s (GPIO5 low: divider on) ===");
    gpio5_set(Gpio5::Low);
    let start = unsafe { sys::esp_timer_get_time() };
    loop {
        if serial_ota::UPDATE_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
            FreeRtos::delay_ms(1000);
            continue;
        }
        let t = (unsafe { sys::esp_timer_get_time() } - start) / 1_000_000;
        let adc2 = lis_average(&mut i2c, 16)
            .map(|(_, adc)| format!("{:.1}", adc[1]))
            .unwrap_or_else(|_| "err".into());
        let temp = tmp1075::read_celsius(&mut i2c).map(|c| format!("{c:.2} C")).unwrap_or_else(|_| "err".into());
        println!("t = {t} s, GPIO23 = {}, ADC2 = {adc2} (avg 16), T = {temp}", level(CHARGER));
        FreeRtos::delay_ms(9300);
    }
}

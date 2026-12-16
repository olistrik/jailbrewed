//! Pin map of the RAPT Pill (PCB rev 3.1). See `HARDWARE.md`.

/// I2C port 0 data. 100 kHz, internal pull-ups.
pub const I2C_SDA: i32 = 25;
/// I2C port 0 clock.
pub const I2C_SCL: i32 = 26;
/// Status LED, active low.
pub const LED: i32 = 18;
/// Charger status: low while USB power is connected. Input with pull-up.
pub const CHARGER: i32 = 23;
/// LIS3DH INT1, active high. RTC GPIO: can wake the chip from deep sleep (ext1).
pub const LIS3DH_INT1: i32 = 34;
/// LIS3DH INT2, active high. RTC GPIO.
pub const LIS3DH_INT2: i32 = 35;
/// Low side of the battery divider on LIS3DH ADC2: low = divider on. Let it float in deep
/// sleep, so the divider takes no current.
pub const BATTERY_DIVIDER: i32 = 5;
/// The stock firmware isolates GPIO12 before deep sleep.
pub const ISOLATE_IN_SLEEP: i32 = 12;

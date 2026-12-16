# RAPT Pill hardware map

This file shows how the ESP32 in the RAPT Pill connects to its peripherals. The data comes from
static analysis of a flash dump of the stock firmware (2.0.2), and from tests on the hardware with
the programs in `src/bin/`. The dump is not in this repository: it holds Wi-Fi credentials,
device certificates and keys.

Tags: **[verified]** = read directly from the disassembly, or measured on the hardware.
**[inferred]** = a conclusion from the code, not proved on the hardware. **[unknown]** = not found.

## Firmware analysed

| Item | Value |
|---|---|
| Chip | ESP32-S0WD rev v1.0, 4 MB flash |
| Framework | ESP-IDF v5.4.1, NimBLE, legacy I2C driver |
| Partitions | `otadata` 0xd000, `phy_init` 0xf000, `ota_0` 0x10000, `ota_1` 0x190000, `nvs` 0x310000 (0x80000) |
| Device type | `PillG1` |
| Active app | `ota_1` (otadata sequence 4): version 2.0.2, built 2026-12-09, ESP-IDF v5.4.1 |
| Other app | `ota_0`: version 2.0.1, built 2026-10-28, ESP-IDF v5.4.1. It uses the same pins. **[verified]** |
| Bootloader | ESP-IDF v5.1.1, built 2023-12-07, no secure boot |
| App rollback | Enabled in the bootloader. **[verified]** In `bootloader_utility_get_selected_boot_partition` (0x40079970 in the bootloader image) it changes `PENDING_VERIFY` (1) to `ABORTED` (4) in both `otadata` entries (0x400799e3, 0x400799f8), and changes `NEW` (0) to `PENDING_VERIFY` for the selected entry (0x40079a30). No anti-rollback (secure version) code. Both `otadata` entries in the original dump have `ota_state` = `VALID` (2), so the stock app also has rollback enabled |

All addresses below are in the `ota_1` image.

## Pin map

| GPIO | Direction | Function | Tag | Evidence |
|---|---|---|---|---|
| 25 | I2C SDA | I2C port 0, internal pull-up | [verified] | `i2c_config_t` in `accel_init_peripherals`, 0x400e077c |
| 26 | I2C SCL | I2C port 0, internal pull-up, 100 kHz | [verified] | same |
| 18 | Output | Status LED, active low | [verified] | LEDC channel with `output_invert = 1`, 0x400e7812 |
| 23 | Input, pull-up | USB power detect: low = USB power connected, also after the charge is complete | [verified] | `gpio_get_level(23)` with "USB charger connected" log, 0x400e7614 |
| 34 | Input | LIS3DH INT1, active high, deep-sleep wake | [verified] | `probe` test 2; ext1 mask, 0x400e51b8 |
| 35 | Input (RTC) | LIS3DH INT2, active high, deep-sleep wake | [verified] | `probe` test 2; ext1 mask, 0x400e51b8 |
| 5 | Output | Low side of the battery divider: low = divider on | [verified] effect; [inferred] circuit | `probe` test 3; `gpio_set_level(5, 0)` in `app_main`, 0x400e2129 |

`probe` = `src/bin/probe.rs`. Results: `results/2026-12-16_probe.log`. The first run used a C
version of tests 1 to 3. It gave the same results for GPIO5, the interrupt lines and ADC2: `results/2026-12-16_hwprobe_c.log`.
Tested board: PCB rev 3.1, ESP32-S0WD rev v1.0, GigaDevice flash (JEDEC ID 0xC86016).

## I2C bus (port 0, 100 kHz)

| Device | 7-bit address | ID check | Driver tag in logs |
|---|---|---|---|
| LIS3DH accelerometer | `0x19` | `WHO_AM_I` (0x0F) = `0x33`, 5 tries | `accel.c`, `lis3dh.c` |
| TMP1075 temperature sensor | `0x48` | register `0x0F` = `0x75`, 5 tries | `tmp1075` |

### LIS3DH configuration [verified]

Before the ID check, the firmware writes CTRL_REG0 (0x1E) = 0x10. This is the default value
(SDO/SA0 pull-up stays connected).

Normal (tilt) mode, written at 0x400e08aa:

| Register | Address | Value | Meaning |
|---|---|---|---|
| CTRL_REG1 | 0x20 | 0x37 | 25 Hz, normal mode, X/Y/Z on |
| CTRL_REG2 | 0x21 | 0x31 | high-pass filter on interrupt 1 |
| CTRL_REG3 | 0x22 | 0x40 | interrupt 1 (IA1) to INT1 pin |
| CTRL_REG4 | 0x23 | 0x88 | block data update, high resolution, ±2 g |
| CTRL_REG5 | 0x24 | 0x00 | |
| CTRL_REG6 | 0x25 | 0x20 | interrupt 2 (IA2) to INT2 pin, active high |
| TEMP_CFG_REG | 0x1F | 0x80 | auxiliary ADC on |
| INT1_CFG | 0x30 | 0x2A | OR of X/Y/Z high events (motion) |
| INT1_THS | 0x32 | 0x04 | |
| INT1_DURATION | 0x33 | 0x03 | |
| INT2_CFG | 0x34 | 0x02 | X high event |
| INT2_THS | 0x36 | 0x0A | |
| INT2_DURATION | 0x37 | 0x08 | |

Tap gesture ("click engine"), written at 0x400e0d04: CTRL_REG1 = 0x77 (400 Hz), CTRL_REG2 = 0x00,
CLICK_THS (0x3A) = 0x80 | threshold, TIME_LIMIT (0x3B), TIME_LATENCY (0x3C), TIME_WINDOW (0x3D),
CLICK_CFG (0x38) = 0x15, CTRL_REG5 = 0x40 (FIFO on), FIFO_CTRL (0x2E) = 0x80 (stream mode).
When the gesture ends, the firmware writes the 25 Hz configuration again.

Data read: 6 bytes from 0xA8 (OUT_X_L with auto-increment), values shifted right by 4.

### TMP1075 configuration [verified]

- Write address byte 0x90, read address byte 0x91 (7-bit 0x48).
- Register writes are 3 bytes: pointer, MSB, LSB.
- At init, CFGR (0x01) = 0x0100: shutdown mode.
- For each reading, CFGR = 0x8100: one-shot conversion, then shutdown again.

## Battery voltage [verified]

The firmware does not link an ESP32 ADC driver. It reads the battery through the
**LIS3DH auxiliary ADC input 2**:

- `TEMP_CFG_REG = 0x80` turns on the auxiliary ADC.
- After the X/Y/Z read, the firmware reads 2 bytes from 0x8A (OUT_ADC2_L with auto-increment)
  and shifts the value right by 6 (10 bit). Code at 0x400e0a50 and 0x400e0cb6 (averaging loop).
- A higher value means a lower voltage. At start, a value above a threshold puts the Pill into
  low-battery sleep before any radio starts.
- Each Pill stores a calibration value `adc_cal` in NVS (namespace `nvs`, type u32 that holds a
  float). It is the raw ADC2 value at the end of a full charge ("Charging voltage endpoint
  detected"), so it marks 4.2 V. **[verified]** In the dump of the tested Pill,
  `adc_cal = -91.884`. At the end of a charge, with USB still connected, ADC2 read -91 and -92
  (`results/2026-12-16_charge_complete.log`).
- At 0x400dd008 the stock firmware computes `1.4 + adc_cal * 0.00078125` (constants at
  0x400d0f78 and 0x400d0f7c). It rejects the calibration with a "battery" error if the result is
  not between 0.8 and 1.6. **[verified]**
- Conversion to millivolts, as in [OpenPill](https://github.com/keredson/openpill)
  (`src/vendor_calibration.c`):

  ```
  mV = (1.4 + (adc_cal - raw) * 0.00078125) * 3000
  ```

  0.00078125 V per LSB is 0.8 V over the 10-bit range of the LIS3DH aux ADC. The factor 3 (a
  divider of 1/3) is **[inferred]**: it is not in the function above, but at `raw = adc_cal` the
  pin is at 1.4 V and the battery at 4.2 V, which agrees with 1/3. One raw step is 2.34 mV of
  battery voltage. On the tested Pill on battery only, ADC2 = -68 gives 4144 mV.
- The debug web page shows this value as "ADC2".

### Measured with the probe [verified]

Raw 10-bit values, average of 16 samples, battery installed, USB charger connected (the battery
was too low to boot the Pill alone). The values show the voltage during charging, not the
battery voltage at rest. A more negative value
means a higher voltage. -508 is the end of the range (input at or above about 1.6 V).

| GPIO5 | ADC1 | ADC2 | ADC3 |
|---|---|---|---|
| input, floating | -508 | -508 | -508 |
| output low | +96.5 | -31.5 | -27.4 |
| output high | -59 | -508 | -411 |

- ADC2 is in range only while GPIO5 is low. The values are stable to about ±0.5 LSB.
- GPIO5 has no strong external pull: with the internal pull-down it reads low, with the internal
  pull-up it reads high. Floating, it reads high.
- **[inferred]** The divider is VBAT, R_top, ADC2, R_bottom, GPIO5. GPIO5 low turns the divider on.
  GPIO5 high or floating stops the current, so ADC2 goes up to the battery voltage and the ADC
  saturates. This also explains why GPIO5 floats high through the divider. The stock firmware
  drives GPIO5 low while awake and lets it float in deep sleep, so the divider takes no current
  in sleep.
- ADC1 and ADC3 also change with GPIO5. Their connections are **[unknown]**. Do not use them.

### Read the battery in your own firmware

1. Set GPIO5 as an output, low. Wait for two new LIS3DH samples (80 ms at 25 Hz). **[verified]**
   ADC2 settles within one sample (40 ms), also after 20 s of deep sleep with the divider off.
   The first sample after GPIO5 goes low can still show the old (saturated) value -508.
   Measured with USB connected: ADC2 = -90, noise ±2 LSB, no drift over 3 s
   (`results/2026-12-16_adcstep.log`, `2026-12-16_adcsettle.log`, probe test 4).
   Measured on battery only, the same day: ADC2 = -68, noise ±1 LSB
   (`2026-12-16_battery_only.log`). The charger raises the battery voltage, so read the
   battery without USB, or expect a higher value while it charges.
2. Read ADC2 from the LIS3DH (`TEMP_CFG_REG = 0x80`, BDU on, 2 bytes from 0x8A, shift right by 6).
3. Set GPIO5 back to an input (or high) before deep sleep.

## Gravity

- The stock firmware stores a per-device gravity formula in NVS: key `expr`, a string in
  namespace `nvs`, in tinyexpr syntax with the variable `angle` (degrees). The result is
  SG × 1000. **[verified]** On the tested Pill it is a fifth-degree polynomial times a linear
  correction: SG 1.0085 at 30°, 1.0454 at 50°, 1.0737 at 70°.
- `angle` is the tilt of the long axis (LIS3DH X) from vertical:
  `atan2(sqrt(y² + z²), |x|)`, 0° to 90°. **[inferred]** OpenPill and GravityMon use the same
  definition; the stock function was not found yet. Flat on a table the Pill reads about 85.5°.

## Status LED [verified]

- LEDC timer: low-speed mode, 10-bit resolution, timer 0, 5000 Hz.
- LEDC channel 0 on GPIO18, output inverted.
- When PWM stops, the firmware sets GPIO18 as a plain output at level 1 (LED off).

## Deep sleep [verified]

- Timer wake (send interval), and a fixed long timer in low-battery sleep.
- ext1 wake, mode `ESP_EXT1_WAKEUP_ANY_HIGH`. The mask holds GPIO35, GPIO34, or both. This
  depends on the power state (code at 0x400e51b8).
- `rtc_gpio_isolate` is called on GPIO12 before sleep (0x400e5207).

## Open points

- The divider ratio is inferred from one point (4.2 V). A second point, for example the
  low-battery threshold of the stock firmware, can confirm the slope.
- What connects to LIS3DH ADC1 and ADC3.
- The charger IC part number. GPIO23 is not the charger status output: it stays low after the
  charge is complete and the charge LED is off (`results/2026-12-16_charge_complete.log`), and
  reads 1 on battery only (`results/2026-12-16_battery_only.log`). The firmware cannot tell
  "charging" from "charge complete".

---
status: accepted
date: 2026-12-16
decision-makers: olistrik
---

# Write our own firmware in Rust on ESP-IDF (`std`)

## Context and Problem Statement

The RAPT Pill has an ESP32-S0WD rev v1.0: a single core chip at 160 MHz, with 4 MB flash. The stock firmware needs the RAPT cloud. We want firmware that works without the cloud, and that we can extend to other RAPT devices.

Which firmware base and which language do we use?

## Decision Drivers

* It must support the chip: classic ESP32, single core, revision v1.0.
* It must build with a normal, maintained setup, so that updates of the base do not break it.
* The owner wants to write and maintain the code in Rust.
* The code must be reusable for other RAPT devices.
* The license must be permissive (MIT).

## Considered Options

* Port GravityMon to the Pill
* Contribute to OpenPill
* Own firmware in Rust, `no_std`, with esp-hal
* Own firmware in Rust, `std`, on ESP-IDF with esp-idf-svc

## Decision Outcome

Chosen option: "Own firmware in Rust, `std`, on ESP-IDF with esp-idf-svc", because it is the only Rust option that supports chip revision v1.0, ESP-IDF builds for a single core chip without special steps, and it already runs on the Pill: I2C, GPIO, deep sleep with motion wake, and update over the serial port.

Details of the choice:

* ESP-IDF v5.5.5, set in `pill/.cargo/config.toml`. With v5.4.1 (the version of the stock firmware), C stdout and `log::info!` print nothing (`pill/results/2026-12-16_run4_idf5.4.1_logdiag.log`).
* The stock bootloader and partition table stay. Our app goes in the stock OTA slots, so a full flash backup restores the stock firmware.

### Consequences

* Good, because the full ESP-IDF is available: Wi-Fi, Bluetooth (NimBLE), OTA, NVS and deep sleep.
* Good, because shared code (for example `crates/serial-ota`) works for every ESP-IDF device.
* Bad, because the first build downloads and builds ESP-IDF: it takes a long time and about 8 GB.
* Bad, because the app image is about 500 KB, without radio code yet. An app slot holds 1.5 MB.
* Bad, because it duplicates work that OpenPill already did. Facts can go both ways, but OpenPill code cannot be copied: GPL-3.0 code cannot go into an MIT project.
* Neutral, because the esp-rs crates for ESP-IDF get fewer updates than esp-hal. If esp-hal supports chip revision v1.0 again, a new ADR can reconsider `no_std`.

### Confirmation

The `probe` and `firmware` programs run on a Pill (PCB rev 3.1, ESP32-S0WD rev v1.0). The logs are in `pill/results/`.

## Pros and Cons of the Options

### Port GravityMon to the Pill

[GravityMon](https://github.com/mp-se/gravitymon) is open firmware for iSpindel-type hydrometers, on Arduino and PlatformIO.

* Good, because it is a finished hydrometer firmware with many integrations.
* Bad, because the Arduino libraries must be rebuilt for a single core chip. Eight builds failed on build-system problems in that rebuild mode (Python environment, SCons version, `LED_BUILTIN`, the `esp_insights` certificate, a double core define).
* Bad, because the maintainer removed the classic ESP32 target, so a port depends on a special setup that each GravityMon update can break.
* Bad, because it is C++, not Rust.

### Contribute to OpenPill

[OpenPill](https://github.com/keredson/openpill) is open firmware for the Pill in C on ESP-IDF, GPL-3.0. We found it after our own tests worked.

* Good, because it already has Bluetooth and Wi-Fi reporting, a web app and Bluetooth updates.
* Good, because one project is less work in total than two.
* Bad, because it is C, not Rust.
* Bad, because GPL-3.0 does not fit the permissive license that we want.
* Bad, because it is for the Pill only.

### Own firmware in Rust, `no_std`, with esp-hal

* Good, because the images are small and the start is fast.
* Good, because esp-hal is the main focus of the esp-rs project.
* Bad, because esp-hal requires ESP32 revision v3.0 or later since esp-hal PR #5812 (issue #5656). The reason is chip errata on older revisions, for example #4903 (`Instant` corruption). The Pill has revision v1.0.
* Bad, because the override `ESP_HAL_CONFIG_MIN_CHIP_REVISION = "100"` is not supported. A test in `no_std` built, but never ran on the Pill.

## More Information

* Hardware facts for the Pill: `pill/HARDWARE.md`.
* The battery formula in `HARDWARE.md` comes from OpenPill, as a fact with credit, not as copied code.

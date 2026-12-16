# Architecture decisions

Each file here records one decision in the [MADR 4.0.0](https://adr.github.io/madr/) format. Read this index first. Open only the ADRs that touch your task. Hardware facts are in the `HARDWARE.md` of each device.

To add an ADR, copy `adr-template.md` to `NNNN-short-title.md`, use the next free number, and add a line to the table below. Do not rewrite an accepted ADR to change the decision: write a new one and mark the old one `superseded by ADR-NNNN`. See ADR 0001 for the rules.

| ADR | Title | Status | Decision |
| --- | --- | --- | --- |
| [0001](0001-record-architecture-decisions-with-madr.md) | Record architecture decisions as MADR 4.0.0 files | accepted | Decisions live in `docs/decisions/`, one file each, with this index. |
| [0002](0002-own-firmware-in-rust-on-esp-idf.md) | Write our own firmware in Rust on ESP-IDF (`std`) | accepted | Own Rust firmware on ESP-IDF v5.5.5 with esp-idf-svc; not a GravityMon port, not OpenPill, not `no_std` esp-hal (needs chip revision v3.0). |
| [0003](0003-ble-config-and-ota-need-usb-power.md) | BLE configuration and OTA need USB power, for now | superseded by ADR-0004 | Setting writes and OTA over BLE work only while GPIO23 shows USB power; broadcasts always work; bonding with USB-only pairing is the planned next step. |
| [0004](0004-ble-security-bonding-with-physical-pairing-window.md) | BLE security: bonding with a physical pairing window, and no stock secrets on the Pill | accepted | 60 s BLE awake limit on battery; copy the stock calibration, then erase the stock secrets on request; LE Secure Connections bonding in a pairing window opened by USB plug-in or a double tap; signed images later; no eFuse flash encryption or Secure Boot. |
| [0005](0005-one-settings-path-ble-and-serial-no-portal.md) | One settings path: GATT over BLE and the serial console, with no captive portal and no settings in the image | accepted | Settings only over bonded BLE and the serial console, with the same rules; `tools/config.yml` for both tools; captive portal and build-time `secrets.yml` removed; a server reply later, in its own ADR. |

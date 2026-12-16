# jailbrewed

Open firmware for KegLand RAPT devices. For us cheap arse customers and freeloaders.

jailbrewed replaces the stock firmware, so the device works without the RAPT cloud.
This is an independent hobby project. It is not affiliated with or endorsed by KegLand.
RAPT and KegLand are trademarks of their owners.

## Status

| Device | Folder | State |
|---|---|---|
| RAPT Pill (hydrometer) | [`pill/`](pill/) | Early. The firmware reads tilt, gravity (with the stock calibration), temperature and battery, broadcasts them over Bluetooth in the RAPT format, takes settings and firmware updates over Bluetooth, sleeps and wakes on motion. Not tested in a fermenter yet. |

Other RAPT devices can follow. Each device gets its own folder.

Do you want a working open Pill now? See [Related work](#related-work).

## Layout

| Path | Contents |
|---|---|
| `pill/` | RAPT Pill: firmware, hardware probe, hardware map (`HARDWARE.md`), test logs |
| `crates/serial-ota/` | Firmware update and control over the UART0 console, for any ESP-IDF device |
| `tools/serial_ota.py` | Host side of the serial update |
| `tools/jb_ble.py` | Bluetooth LE tool: scan, status, settings, commands |
| `docs/decisions/` | Architecture decision records (ADRs): why the project is built this way |

The firmware is in Rust, on ESP-IDF (`std`), with [esp-rs](https://github.com/esp-rs).

## Before you flash anything

Make a full backup of the flash first. It is the only way back to the stock firmware.
The backup holds your Wi-Fi credentials, the device certificates and keys.
**Do not publish or share a flash backup.** See [`pill/README.md`](pill/README.md).

## Related work

| Project | What it is |
|---|---|
| [OpenPill](https://github.com/keredson/openpill) | Open firmware for the RAPT Pill in C (ESP-IDF, GPL-3.0), with the same goal as this project. It already has Bluetooth and Wi-Fi reporting, a web app and Bluetooth updates. Its battery formula is in our `HARDWARE.md`. |
| [rapt-pill-interopt](https://github.com/lichuu/rapt-pill-interopt) | Replacement firmware for the RAPT Pill in C (ESP-IDF), with a browser flasher, and reverse-engineering notes and scripts (Ghidra): the GATT table, the HTTP handlers, captured REST payloads. |
| [Rapt-Details](https://github.com/BestEnemies/Rapt-Details) | Reverse-engineering notes for RAPT devices: a Pill teardown and firmware analysis, the Bluetooth protocols of the Pill, Laser Level and FridgeG5 chamber, and a replacement firmware for the chamber screen. |
| [RaptHooker](https://github.com/roguecode/BrewHooker) | A local dashboard for RAPT Pills and other hydrometers (TypeScript, GPL-3.0), on a Raspberry Pi or in Docker. It decodes the Pill BLE broadcasts (v1 and v2), so it also receives jailbrewed. It forwards readings by webhook to Grainfather, Brewfather, Home Assistant and others, and accepts ESP32 relays (ESPHome) near the fermenter for a host without Bluetooth. |
| [rapt-ble](https://github.com/sairon/rapt-ble) | The Python parser of the Pill BLE broadcasts that the Home Assistant RAPT Bluetooth integration uses. With an ESPHome Bluetooth proxy, Home Assistant also receives jailbrewed. |
| [GravityMon](https://github.com/mp-se/gravitymon) | Open firmware for iSpindel-type hydrometers. It does not support the Pill hardware. We looked at a port and chose our own firmware instead. |

## License

MIT. See [LICENSE](LICENSE).

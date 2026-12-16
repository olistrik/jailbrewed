# jailbrewed: RAPT Pill

Firmware for the RAPT Pill hydrometer (device type `PillG1`, ESP32-S0WD, 4 MB flash).

The pins, the sensors and how the stock firmware uses them are in [HARDWARE.md](HARDWARE.md).

## Programs

| Program | What it does |
|---|---|
| `firmware` | Each wake: reads tilt, gravity, temperature, battery and USB power, broadcasts them over BLE, and waits 3 s for a serial command or a BLE connection. Then deep sleep until the next wake (setting `sleep_s`) or motion. With USB power it stays awake and updates the broadcast every second. |
| `probe` | Hardware tests: GPIO5, the LIS3DH interrupt lines, the effect of GPIO5 on the ADCs, ADC2 settling. Then a status line every 10 s. It does not sleep. |

Both programs run the serial update (crate [`serial-ota`](../crates/serial-ota/)), so you can
change programs without download mode. The `firmware` can also be updated over Bluetooth (see
below). A program marks itself valid only when its update paths run. The stock bootloader has app rollback enabled, so a broken program goes back to the
previous one at the next reset.

## Tested hardware

PCB rev 3.1, ESP32-S0WD rev v1.0, GigaDevice flash (JEDEC ID 0xC86016). Other revisions can
differ. Run the `probe` first and compare its output with `results/2026-12-16_probe.log`.

## Connect

You need a 3.3 V USB serial adapter. Open the Pill and connect:

| Pill | Adapter |
|---|---|
| GPIO1 (U0TXD) | RX |
| GPIO3 (U0RXD) | TX |
| GND | GND |
| IO0 | to GND by hand, only for download mode |

Serial: 115200 baud. For download mode, hold IO0 at GND while you reset the Pill (or connect
power). The commands below use `--before no-reset --after no-reset`, because they do not
expect the adapter to control EN and IO0.

The Pill needs its battery to start. With a low battery it starts only with USB power connected.

## Build

1. Install the Rust toolchain for Xtensa with [espup](https://github.com/esp-rs/espup):
   `espup install`. This writes `~/export-esp.sh`.
2. Install `ldproxy`: `cargo install ldproxy`.
3. Install `esptool` version 5 or later. Version 4 uses `write_flash` and `no_reset` with underscores.
4. Run `./build.sh`.

The first build downloads and builds ESP-IDF v5.5.5 into `.embuild/`. This takes a while and
about 8 GB. The output is `target/firmware.bin` and `target/probe.bin`.

`build.sh` has workarounds for NixOS. On other systems it runs `cargo build --release`.

## First install

All `esptool` commands below need download mode. Set it again before each command.

1. **Back up the full flash, two times, and compare.**
   The backup holds your Wi-Fi credentials, the device certificates and keys.
   **Do not publish or share it.**

   ```sh
   esptool --port /dev/ttyUSB0 --baud 460800 --before no-reset --after no-reset \
     read-flash 0 0x400000 pill-backup-1.bin
   esptool --port /dev/ttyUSB0 --baud 460800 --before no-reset --after no-reset \
     read-flash 0 0x400000 pill-backup-2.bin
   cmp pill-backup-1.bin pill-backup-2.bin && echo identical
   ```

2. **Write the probe to the first app slot (`ota_0`) and erase `otadata`.**
   With `otadata` erased, the bootloader starts `ota_0`. The bootloader and the partition table
   stay as they are.

   ```sh
   esptool --port /dev/ttyUSB0 --baud 460800 --before no-reset --after no-reset \
     write-flash 0x10000 target/probe.bin
   esptool --port /dev/ttyUSB0 --baud 460800 --before no-reset --after no-reset \
     erase-region 0xd000 0x2000
   ```

3. Reset the Pill without IO0 at GND, and read the probe output:
   `python3 ../tools/serial_ota.py monitor 60` (needs `pyserial`).

## Update over the serial port

No download mode needed. The update writes the other app slot, then restarts.

```sh
python3 ../tools/serial_ota.py flash target/firmware.bin
```

While the firmware sleeps, the tool repeats `PING` until the Pill wakes (at most 20 s).
Other commands: `ping`, `sleep` (lets the Pill sleep again), `reboot`, `monitor [seconds]`,
`settings` and `set` (see [Settings](#settings)).

## Settings

Change the settings over Bluetooth (`jb_ble.py`, bonded) or over the serial port
(`serial_ota.py`, which needs the Pill open, as a firmware install does). Both use the same
rules ([ADR 0005](../docs/decisions/0005-one-settings-path-ble-and-serial-no-portal.md)).
For many settings at once, use a file:

```sh
cp ../tools/config.example.yml ../tools/config.yml   # git ignores config.yml
python3 ../tools/jb_ble.py set --file ../tools/config.yml
python3 ../tools/serial_ota.py set --file ../tools/config.yml
python3 ../tools/serial_ota.py set sleep_s=900       # key=value also works
```

YAML files need PyYAML; a `.json` file works without it. `config.yml` holds your Wi-Fi
password: do not publish or share it. Errors name the key, never the value.

| Setting | Values | Default |
|---|---|---|
| `sleep_s` | 10 to 86400: seconds between wakes | 20 |
| `name` | 1 to 29 ASCII characters: the BLE name | `jailbrewed Pill` |
| `wifi_ssid` | Wi-Fi network (2.4 GHz); empty: no Wi-Fi | empty |
| `wifi_pass` | empty, or 8 to 63 characters; reads show `********` | empty |
| `push_url` | `http://`, `https://`, `mqtt://` or `mqtts://` URL (MQTT: the path is the topic) | empty |
| `wifi_interval_s` | 900 to 86400: least time between Wi-Fi reports | 900 |

## Status LED

| Signal | Meaning |
|---|---|
| Fast blink (5 Hz) | A firmware update runs (Bluetooth or serial) |
| Slow blink (1 Hz) | The pairing window is open: `pair` works now |
| 3 short flashes | A new bond was made |
| 1 short flash | Settings stored, or `forget_other_bonds` / `erase_stock_secrets` done |
| 2 short flashes | After a USB plug-in: the Wi-Fi report was sent |
| 1 long flash | After a USB plug-in: the Wi-Fi report failed (`status` shows why, in `wifi`) |

Otherwise the LED is off, to save the battery. The charge LED is a different LED, which the
charger controls.

## Bluetooth

The `firmware` broadcasts the RAPT v2 metrics packet at each wake, the same format as the stock
firmware. Receivers that decode it, such as the Home Assistant RAPT integration (`rapt-ble`),
work without changes. Gravity comes from the calibration formula that the stock firmware
stored in NVS (`expr`), and the battery from `adc_cal`. See `HARDWARE.md`.

The GATT service gives status, settings and commands. Use `tools/jb_ble.py` (needs `bleak`;
on Linux it registers its own BlueZ pairing agent for `pair`):

```sh
python3 ../tools/jb_ble.py scan
python3 ../tools/jb_ble.py status
python3 ../tools/jb_ble.py pair            # in the pairing window, see below
python3 ../tools/jb_ble.py settings
python3 ../tools/jb_ble.py set sleep_s=900
python3 ../tools/jb_ble.py sleep
```

Settings: see [Settings](#settings).

**Security ([ADR 0004](../docs/decisions/0004-ble-security-bonding-with-physical-pairing-window.md)).**
Reads and broadcasts are open. Every write (settings, commands, updates) needs a bonded
central. A new bond is possible only in the **pairing window**: connect USB power to the Pill
and the window opens for 120 s (on battery the Pill sees the plug-in at its next wake).
Restarts, crashes and updates do not open the window; a power-on reset does. Then run `pair`.
Outside the window the Pill pairs without a bond, and writes stay refused.

Recovery (a lost phone or computer): open the window, `pair` the new central, then send
`forget_other_bonds` from it while the window is still open.

Firmware updates and `erase_stock_secrets` also need USB power. On battery a BLE connection
keeps the Pill awake for 60 s at most; with USB power the Pill stays awake, so it is always
connectable.

Wi-Fi reports (experimental: an HTTP report is tested on one Pill; HTTPS, MQTT and the
15-minute interval on battery are not tested yet): build with
`FEATURES="wifi https mqtt" ./build.sh`, then set `wifi_ssid`, `wifi_pass` and `push_url`. A
wake sends one report in the iSpindel JSON format when `wifi_interval_s` has passed since the
last report. Wakes between reports only broadcast over BLE. Grainfather and Brewfather take at
most one reading each 15 minutes. A plug-in of USB power sends a report at once, to test the
settings: the `wifi` field of `status` then shows the result, for example
`failed: HTTP request failed: server not reachable? (ESP error 28674)`.
Sizes: [docs/wifi-size.md](../docs/wifi-size.md).

Firmware update over Bluetooth (about 25 s for a 940 KB image on Linux):

```sh
python3 ../tools/jb_ble.py ota target/firmware.bin
```

The new firmware starts as "pending verify". If it does not mark itself valid, the next
reset starts the previous firmware again. The serial update stays available as a fallback.

## Restore the stock firmware

In download mode:

```sh
esptool --port /dev/ttyUSB0 --baud 460800 --before no-reset --after no-reset \
  write-flash 0 pill-backup-1.bin
esptool --port /dev/ttyUSB0 --baud 460800 --before no-reset --after no-reset \
  verify-flash 0 pill-backup-1.bin
```

## Results

`results/` holds the logs of the tests that `HARDWARE.md` refers to.

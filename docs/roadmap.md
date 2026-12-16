# Roadmap

Proposals that are not decided yet. A proposal becomes an ADR in `decisions/` when we
decide to build it.

## Proposal: BLE gateway

A small ESP32 board near the fermenter receives the BLE broadcasts of the Pill (RAPT v2
format) and sends each reading over Wi-Fi to a `push_url`: a self-hosted server or a
service such as Grainfather.

- Why: a BLE broadcast takes milliseconds; a Wi-Fi report keeps the radio on for seconds
  at more than 100 mA. KegLand gives about 5 months of battery with Wi-Fi and more than
  2 years with Bluetooth only. A Pill charges very slowly.
- Why a gateway: the server (hestia) has no Bluetooth and is not near the fermenter.
- Prior art: the stock RAPT Pill in Bluetooth mode needs a mains-powered RAPT device as a
  bridge (fermentation chamber, temperature controller, glycol chiller). Tilt has Tilt Pi.
- Prior art that already works with our broadcasts: [RaptHooker](https://github.com/roguecode/BrewHooker)
  runs in Docker on a host without Bluetooth and takes ESP32 relays (ESPHome) near the
  fermenter, with webhooks to Grainfather. Try it before we write our own gateway.
- If we write our own: firmware in this repo, in Rust, set up over serial or BLE as the Pill (ADR 0005).
- Open: settings for a BLE-only Pill go over GATT, so the gateway must be bonded to the
  Pill (ADR 0004). BLE broadcasts are not authenticated: anyone in range can send readings.

## Proposal: batch the readings between Wi-Fi reports

Now a Wi-Fi report holds only the reading of the wake that sends it (iSpindel JSON), at
most one every `wifi_interval_s` (at least 900 s). The readings of the wakes between two
reports are only in the BLE broadcasts.

Proposal: keep the readings of the wakes between reports in RTC memory (8 KB on the
ESP32; about 16 bytes for each reading with a time offset), and send them all in the next
report, with times.

- Gives the full history to a self-hosted server, with one Wi-Fi start for each 15 minutes.
- Needs a report format of our own: iSpindel JSON has no time and no array. Services such
  as Grainfather take one reading each 15 minutes and no batches, so the server must take
  the batch and forward one reading to them.
- Open: the times come from the RTC clock, which drifts (the 150 kHz RC clock is off by
  some percent); the server can correct them from the time of the report. A power-on reset
  clears RTC memory: the readings since the last report are lost.

## Proposal: self-hosted server

A server on a NixOS homelab (hestia) as the replacement of the RAPT cloud: it receives
reports from Pills and gateways, keeps the readings, forwards one reading each 15 minutes
to Grainfather, and sends settings back in the reply to a Wi-Fi report. MVP: settings and
forwarding to Grainfather.

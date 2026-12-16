---
status: accepted
date: 2026-12-16
decision-makers: olistrik
---

# One settings path: GATT over BLE and the serial console, with no captive portal and no settings in the image

## Context and Problem Statement

The Pill needs settings: the time between wakes, the BLE name, and for Wi-Fi reports the network, its password and a report URL. By 16 December 2026 the firmware had four ways to set them:

1. BLE GATT writes from `tools/jb_ble.py`, bonded (ADR 0004).
2. `secrets.yml`, built into the firmware image and applied at the first boot of a build with new values.
3. A captive portal (cargo feature `portal`): an access point with a DNS server and an HTTP form, opened at a USB plug-in when Wi-Fi was not set up or did not work.
4. Planned: settings in the reply of a self-hosted server to a Wi-Fi report (see `docs/roadmap.md`).

Each path needs its own rules, tests and security review. Which paths do we keep?

## Decision Drivers

* Small attack surface: the Pill sits in a fermenter for weeks, in radio range of strangers.
* One set of rules for settings, one security model.
* No Wi-Fi password in a firmware image: images get shared.
* Every user can set up the Pill. A user installs the firmware with a computer and a serial adapter, so every user has those. Not every computer has BLE.
* Flash and IRAM: the build with all Wi-Fi features had about 11 KB of IRAM free.

## Considered Options

* Keep all paths
* BLE only
* BLE and serial, with a settings file for the tools (chosen)

## Decision Outcome

Chosen option: "BLE and serial, with a settings file for the tools", because it covers every user (serial for a computer without BLE) with one set of rules in the firmware, no HTTP server, no access point, and no password in an image.

* The firmware takes settings only from BLE GATT writes (bonded, ADR 0004) and from the serial console (`SETTINGS`, `SET <json>`). Both use `Settings::merged`, `validate` and `store`.
* The serial console is not authenticated. It needs the Pill opened, the same physical access as a firmware install over serial, which can do anything anyway.
* `tools/config.yml` (git ignores it; example in `tools/config.example.yml`) holds settings for `jb_ble.py set --file` and `serial_ota.py set --file`. The tools check that text values are text, and errors name the key, never the value.
* The captive portal is removed: `src/portal.rs`, the `portal` feature and the `portal_pass` setting. It was built and tested: it works, after a fix for the esp-idf-svc access point default that offers 8.8.8.8 as the DNS server. The code stays in the git history (commits up to `aa45871`).
* `secrets.yml` in the build is removed. The firmware drops keys in NVS that it does not know, so settings stored by older builds (such as `portal_pass`) do not reset the other settings.
* A USB plug-in sends a Wi-Fi report at once, and the BLE status shows the result (`wifi`), so a user sees from the CLI if the Wi-Fi settings work.
* A self-hosted server can later send settings in its reply to a report. That needs its own ADR; it will use the same model and rules.

### Consequences

* Good, because the firmware has one settings model, two transports and no network server.
* Good, because no image holds a Wi-Fi password.
* Good, because the Wi-Fi build is about 40 KB smaller and IRAM has more room.
* Bad, because a phone alone cannot set up the Pill: the user needs a computer with BLE or a serial adapter. A Web Bluetooth page (Chrome on Android and desktop) can use the same GATT service later, with no firmware change.
* Bad, because settings over serial need the Pill opened.
* Neutral, because `config.yml` on the computer holds the Wi-Fi password as plain text, as many other device tools do.

### Confirmation

* Done on the Pill on 16 December 2026: after an update from a build with `portal_pass` in NVS, the Wi-Fi settings stayed; `jb_ble.py set --file` wrote a YAML file; the status showed a failed report with a readable reason.
* Not done yet: `serial_ota.py settings` and `set` on the Pill (the serial wires were not connected).

## Pros and Cons of the Options

### Keep all paths

* Good, because a phone alone can set up Wi-Fi (the portal).
* Bad, because the portal is an HTTP server, a DNS server and an access point with a public default password: the largest attack surface in the firmware.
* Bad, because phone portal detection is fragile: it needs the right DHCP DNS offer, and it depends on the phone OS.
* Bad, because a password in `secrets.yml` goes into the image, and images get shared.
* Bad, because four paths need four sets of tests.

### BLE only

* Good, because there is one transport.
* Bad, because not every computer has BLE, and those users cannot set up Wi-Fi.

### BLE and serial, with a settings file for the tools

* Good, because every user who can install the firmware can also set it up.
* Good, because the serial path has the same trust as the firmware install that it follows.
* Bad, because the serial path needs the Pill opened after it is closed.

---
status: accepted
date: 2026-12-16
decision-makers: olistrik
---

# BLE security: bonding with a physical pairing window, and no stock secrets on the Pill

## Context and Problem Statement

ADR 0003 allows BLE setting writes and OTA while USB power is connected. Charging the Pill takes a very long time, so the Pill is open for hours, often with nobody near it. In that time anyone within radio range can install their own firmware, and that firmware can read all of the flash: the flash is not encrypted.

The flash holds secrets. The stock firmware left these in NVS:

| Secret | NVS location | Needed by our firmware? |
| --- | --- | --- |
| KegLand cloud identity: AWS IoT certificate and key, thing name, refresh token | namespace `nvs`: `aws_cert`, `aws_key`, `aws_thing`, `shadow_thing`, `refresh_tok` | No |
| Account data | namespace `nvs`: `legacy_email`, `legacy_sub` | No |
| Wi-Fi SSID and password | namespace `espwifimgr` | No |
| Bonds of the stock BLE service | namespace `nimble_bond` | No |
| Calibration (`adc_cal`, `expr`, `cal_a1`/`cal_d1`, `cal_a2`/`cal_d2`, `temp_offset`) | namespace `nvs` | Yes, but it is not secret |

Later our firmware will hold its own secrets: BLE bond keys, and Wi-Fi credentials or service tokens if it reports over Wi-Fi.

Also, a BLE connection keeps the Pill awake. Anyone in range can connect again and again and empty the battery, also on battery power.

How do we protect the Pill against a stranger within radio range, and keep a recovery that needs no serial adapter?

## Decision Drivers

* A stranger in radio range must not be able to change settings, install firmware or read secrets.
* A stranger must not be able to empty the battery.
* Recovery (a lost phone, a new phone) must work without opening the Pill and without a serial adapter.
* The Pill has no buttons and no display. Its physical inputs are USB power (GPIO23) and motion (the LIS3DH, which also detects taps).
* Broadcasts must work for every receiver without pairing.
* A user must be able to return to the stock firmware.
* Physical access to the Pill is out of scope: the Pill lives in the user's home, and with physical access the flash can be read anyway.

## Considered Options

* Remove the stock secrets from the Pill
* Limit the time that a BLE connection keeps the Pill awake on battery
* LE Secure Connections bonding, with new bonds accepted only in a short pairing window that a physical action opens
* Signed firmware images, checked by the app before it sets the new boot slot
* Flash encryption and Secure Boot (eFuses)
* Keep ADR 0003 (USB power level only)

## Decision Outcome

Chosen options, in this order:

1. **Limit the awake time on battery.** On battery, a BLE connection keeps the Pill awake for 60 s at most at each wake. A serial `STAY` has no limit, because it needs physical access.
2. **Remove the stock secrets.** At each start the firmware copies the stock calibration to its own namespace `jb_cal` (once, with a read-back check). The command `erase_stock_secrets` then erases the secrets in the table above. It needs USB power and runs only after the copy. It is a command, not automatic, because a user without a flash backup can want the secrets for a return to the stock firmware. A full flash restore puts them back.
3. **Bonding with a physical pairing window.** It replaces the USB power level check of ADR 0003:
   * A physical action opens a pairing window of a few minutes: connecting USB power (the event, not the level), or a double tap on the Pill.
   * New bonds are accepted only in the window. The pairing method is "Just Works", because the Pill cannot show or enter a passkey.
   * Setting writes, OTA and commands need an encrypted link to a bonded device. Reads of the status, and broadcasts, stay open.
   * OTA also needs USB power, for power safety, not for security.
   * Recovery: do the physical action and pair again. "Forget all bonds" needs a physical action too.
4. **Later: signed firmware images**, before our firmware stores secrets of its own (Wi-Fi reports).

Rejected:

* **Flash encryption and Secure Boot.** The eFuse changes are permanent, and a mistake bricks the Pill. They block a return to the stock firmware. This chip is revision 1, and published fault injection attacks break both features on revisions below 3. On the ESP32, NVS encryption needs flash encryption, so there is no cheaper method.
* **Keep ADR 0003.** The Pill is open for the full charge time.

ADR 0003 is superseded by this ADR. Its USB power level check stays in the firmware until bonding (step 3) works.

### Consequences

* Good, because a remote attacker can do almost nothing without a physical action by the user.
* Good, because the most valuable secrets (the KegLand cloud identity) are not on the Pill after `erase_stock_secrets`.
* Good, because a bonded phone can change settings on battery, so `sleep_s` can change during a fermentation.
* Good, because recovery needs no serial adapter.
* Bad, because "Just Works" pairing does not protect against an active attacker during the short pairing window.
* Bad, because physical access still gives everything, including bond keys and future Wi-Fi credentials.
* Bad, because our own bonds will also live in namespace `nimble_bond`. `erase_stock_secrets` must not run after the first bond; the firmware refuses a second run.
* Neutral, because a user must make a flash backup before `erase_stock_secrets` to keep the option of the stock cloud.

### Confirmation

* Step 1: on battery, a connection that stays open ends with a deep sleep after about 60 s (firmware log).
* Step 2: after `erase_stock_secrets`, a new NVS dump lists none of the secret keys, and battery and gravity values are unchanged.
* Step 3: a write without a bond fails; pairing outside the window fails; pairing in the window works; a bonded write works on battery.

## Pros and Cons of the Options

### Remove the stock secrets

* Good, because it removes the highest impact (cloud identity leak) without any new protocol.
* Bad, because a return to the stock cloud then needs the flash backup or a new registration.

### Limit the awake time on battery

* Good, because it stops the battery drain attack with a few lines of code.
* Neutral, because a long BLE session on battery ends after 60 s; the next wake allows a new one.

### Bonding with a physical pairing window

* Good, because it uses the standard BLE security, which phones and Web Bluetooth support.
* Good, because the physical action proves that the user is near the Pill, and USB power alone does not.
* Bad, because "Just Works" gives no protection against a man in the middle during the window.

### Signed firmware images

* Good, because malicious firmware fails even if the BLE security fails.
* Bad, because of the key: a project key blocks own builds, and a key per user makes every user sign their builds.

### Flash encryption and Secure Boot

* Good, because a flash dump does not show the secrets.
* Bad, because the eFuses are permanent, the chip revision is vulnerable, and a stock restore becomes impossible.

### Keep ADR 0003

* Good, because it exists and works.
* Bad, because the Pill is open to anyone in range for the full charge time.

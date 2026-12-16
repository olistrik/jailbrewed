---
status: "superseded by ADR-0004"
date: 2026-12-16
decision-makers: olistrik
---

# BLE configuration and OTA need USB power, for now

## Context and Problem Statement

The Pill firmware gets Bluetooth LE for three jobs: reporting, configuration and firmware updates (OTA). A GATT connection that can change settings or write firmware is open to anyone within radio range, unless the firmware restricts it. The Pill has no buttons and no display. The only physical inputs are motion (the LIS3DH) and USB power, which the firmware sees on GPIO23 (`pill/HARDWARE.md`).

Who may change settings or flash firmware over BLE?

## Decision Drivers

* A stranger in radio range must not be able to change settings or flash firmware.
* The first version must be simple, so that BLE configuration and OTA can be built and tested soon.
* A lost key or bond must be recoverable without opening the Pill and without a serial adapter.
* Reporting (broadcasts) must work for every receiver, without pairing.

## Considered Options

* A: USB power required: configuration and OTA work only while GPIO23 shows USB power
* B: Passkey pairing: LE Secure Connections with a fixed passkey, set once over serial
* C: Both: pairing for configuration, USB power for OTA
* No protection

## Decision Outcome

Chosen option: "A: USB power required", because it needs no keys and no setup, it can be built now, and it limits changes to a person who has the Pill in their hands. It is the first step, not the final design: the link must get encryption and authentication later (see More Information).

Rules:

* Broadcasts (the RAPT v2 metrics packet) do not need USB power.
* A GATT write that changes a setting, and every OTA command, is refused while GPIO23 is high (no USB power). Reads of status and settings are allowed.
* If USB power goes away during an OTA, the OTA stops. The app rollback in the bootloader protects against a partial update.

### Consequences

* Good, because there are no keys to lose, so recovery is not a problem yet.
* Good, because the serial update stays as a fallback that does not depend on BLE.
* Bad, because the link is not encrypted: a person in range can read status and settings.
* Bad, because the Pill must be taken out of the fermenter and plugged in to change a setting.
* Bad, because a person who can plug in USB power near a Pill in range can change it. This is accepted, because that person has physical access anyway.

### Confirmation

A test with USB power disconnected shows that every setting write and OTA command is refused, and that broadcasts continue.

## Pros and Cons of the Options

### B: Passkey pairing

* Good, because the link is encrypted and authenticated, and settings can change while the Pill floats.
* Bad, because it needs a setup step, and a lost passkey needs the serial port. That recovery method is not acceptable.

### C: Both

* Good, because it is the most restrictive.
* Bad, because it has the setup and recovery problems of B, and the inconvenience of A.

### No protection

* Bad, because anyone in range can flash the Pill.

## More Information

Planned next step, in a new ADR that supersedes this one: LE Secure Connections with bonding, where **new bonds are accepted only while USB power is connected**. A bonded device can then change settings without USB power. Recovery from a lost bond needs only USB power: plug in the Pill and pair again. This meets the recovery driver without serial. Open questions for that ADR: how many bonds to keep, whether OTA still needs USB power, and how to clear all bonds (for example a long USB power connection with the Pill upside down).

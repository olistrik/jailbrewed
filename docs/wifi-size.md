# Wi-Fi reports: what fits in the Pill's app slot

Measured on 2026-12-16 with ESP-IDF v5.5.5, esp-idf-svc 0.54, esp32-nimble 0.14. All
images include BLE (NimBLE), the serial and BLE updates and the sensors. The app slot of the
stock partition table is 0x180000 = 1,572,864 bytes (two slots, `ota_0` and `ota_1`).

## Image size by feature

Build: `FEATURES="wifi https" ./build.sh` (see `pill/Cargo.toml`).

| Features | Before size settings | With size settings | Free in slot | Added by the feature |
| --- | ---: | ---: | ---: | ---: |
| (none: BLE only) | 964,128 | 831,008 | 741,856 | |
| `wifi` (HTTP POST) | 1,564,256 | 1,371,792 | 201,072 | +540,784 Wi-Fi, lwIP, WPA, HTTP client, mbedTLS |
| `wifi https` | 1,635,040 | 1,391,488 | 181,376 | +19,696 CA bundle (common CAs) |
| `wifi mqtt` | 1,601,840 | 1,405,072 | 167,792 | +33,280 MQTT client |
| `wifi https mqtt` | 1,672,672 | 1,424,688 | 148,176 | |
| `wifi portal` | 1,618,512 | 1,416,112 | 156,752 | **+44,320 access point, HTTP server, DNS, form** |
| `wifi https portal` | 1,689,280 | 1,435,792 | 137,072 | |
| `wifi https mqtt portal` | 1,727,840 | 1,469,056 | 103,808 | |

Before the size settings, only `wifi` with plain HTTP fit (8,608 bytes free).

**A Wi-Fi push costs about 540 KB. A captive portal on top costs about 44 KB.** The ESP-IDF
HTTP client links mbedTLS also for plain HTTP, so HTTPS adds only the CA bundle.

## Size settings

In `pill/sdkconfig.defaults` and `pill/Cargo.toml`. Together they save 133 KB on the BLE-only
image and 259 KB on the full image:

* silent assertions (`CONFIG_COMPILER_OPTIMIZATION_ASSERTIONS_SILENT`)
* no error name table (`CONFIG_ESP_ERR_TO_NAME_LOOKUP=n`): errors show as numbers
* no IPv6 (`CONFIG_LWIP_IPV6=n`)
* no WPA Enterprise, no WPA3 OWE (WPA2 and WPA3 SAE stay)
* the common CA bundle instead of the full one
* newlib nano printf (ESP-IDF logs only; Rust does not use printf)
* no BLE central and observer roles (the Pill does not scan or connect out)
* Rust: `lto = "fat"`, `codegen-units = 1`

Possible further savings, not done yet: a lower maximum log level, a smaller mbedTLS
configuration, Wi-Fi IRAM options off (saves IRAM, costs speed).

## RAM

Static use, from `xtensa-esp32-elf-size`:

| Section | BLE only | All features | Limit |
| --- | ---: | ---: | ---: |
| IRAM (`.iram0.text` + vectors) | 90,443 | 120,095 | 131,072 |
| DRAM (`.data` + `.bss`) | 22,504 | 40,740 | about 180 KB with the heap |

IRAM is close to its limit with all features (about 11 KB free). If it overflows, turn off
`CONFIG_ESP_WIFI_IRAM_OPT` and `CONFIG_ESP_WIFI_RX_IRAM_OPT`. The heap at runtime with Wi-Fi
and BLE together is not measured yet.

## Notes for the design

* The BLE settings already set the Wi-Fi credentials and the report URL (bonded writes, ADR
  0004). The portal adds setup from any phone without an app. iOS has no Web Bluetooth, so for
  iPhone users the portal is the only setup without an app.
* The portal is an open access point. The firmware runs it only in the pairing window and only
  when no Wi-Fi report is configured.
* The report uses the iSpindel JSON format (`name`, `ID`, `angle`, `temperature`,
  `temp_units`, `battery` in V, `gravity`, `interval`), which Brewfather, Home Assistant,
  BrewSpy and others accept.
* Not measured yet: the time and the battery cost of a Wi-Fi report at each wake.

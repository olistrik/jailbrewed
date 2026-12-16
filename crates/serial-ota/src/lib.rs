//! Firmware update and control over UART0 (the console port) of an ESP-IDF app.
//!
//! Use:
//! 1. Call [`start`] early in `main`, before code that can fail.
//! 2. Call [`confirm_running_app`] when the app works. With app rollback in the bootloader,
//!    an app that does not confirm itself is replaced by the previous app at the next reset.
//! 3. Before deep sleep, check [`STAY_AWAKE`] and [`UPDATE_ACTIVE`].
//!
//! Protocol (host: `tools/serial_ota.py`). The device answers with lines that start with `#`,
//! so the host can skip log lines. Commands are text lines that end with `\n`:
//!
//! - `PING` -> `#PONG <build id> <running slot> <slot state>`
//! - `STAY` -> `#STAY`; `SLEEP` -> `#SLEEP`. Any command keeps the Pill awake; `SLEEP`
//!   lets it go back to deep sleep.
//! - `REBOOT` -> `#REBOOT`, then a restart
//! - Any other command goes to the app handler (see [`set_app_handler`]), if one is set. Its
//!   answer is sent as one line. Lines can be up to 1024 bytes.
//! - `OTA <size> <crc32 hex>` -> erases `size` bytes of the other OTA slot, then
//!   `#OTA READY <max chunk>`. Then, for each chunk, the host sends
//!   `<len: u32 LE> <len bytes> <crc32 of the bytes: u32 LE>` and waits for the answer:
//!   - `#OTA OK <offset>`: the chunk is written, `offset` is the new total.
//!   - `#OTA RETRY <offset>`: CRC error or timeout. The chunk is not written: send it again.
//!   - `#OTA ERR <text>`: the update is stopped. The running app stays the boot app.
//!
//!   After the last chunk the device checks the CRC32 of the whole image, lets ESP-IDF check
//!   the image, sets the new slot as boot slot and answers `#OTA DONE`, then restarts.
//!   The bootloader starts the new app with state PENDING_VERIFY. If the new app does not
//!   mark itself valid before the next reset, the bootloader starts this app again.

pub mod session;

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use esp_idf_svc::hal::delay::TickType;
use esp_idf_svc::hal::gpio::{AnyIOPin, InputPin, OutputPin};
use esp_idf_svc::hal::uart::{config::Config, Uart, UartDriver};
use esp_idf_svc::hal::units::Hertz;
use esp_idf_svc::ota::{EspOta, SlotState};

/// Set while an update runs. Do not write to the console then: the update protocol uses it.
pub static UPDATE_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Set by any command, cleared by `SLEEP`. While set, the app must not go to deep sleep.
pub static STAY_AWAKE: AtomicBool = AtomicBool::new(false);

static BUILD_ID: OnceLock<&'static str> = OnceLock::new();

/// Handles a command line that this crate does not know. Returns the answer line (start it
/// with `#`), or None for a command that the app does not know either.
pub type AppHandler = fn(&str) -> Option<String>;
static APP_HANDLER: OnceLock<AppHandler> = OnceLock::new();

/// Sets the handler for app commands, such as settings. Serial access needs the device
/// opened, so the handler can trust the caller as much as a firmware update.
pub fn set_app_handler(handler: AppHandler) {
    let _ = APP_HANDLER.set(handler);
}

/// Longest command line.
const MAX_LINE: usize = 1024;

/// Largest chunk the host may send. The UART RX buffer holds one chunk and its header.
const MAX_CHUNK: usize = 4096;
/// Time without a byte inside a chunk before the device asks for the chunk again.
const BYTE_TIMEOUT_MS: u64 = 1000;
/// Time without a chunk before the device stops the update.
const CHUNK_TIMEOUT_MS: u64 = 10_000;

/// Installs the UART0 driver (receive only; replies go through stdout, as the log does)
/// and starts the listener thread. `build_id` is the text that `PING` returns.
/// Returns true when the listener thread runs.
pub fn start(
    uart: impl Uart + 'static,
    tx: impl OutputPin + 'static,
    rx: impl InputPin + 'static,
    build_id: &'static str,
) -> anyhow::Result<bool> {
    let _ = BUILD_ID.set(build_id);
    let (ready, ready_rx) = std::sync::mpsc::channel::<()>();
    let config = Config::new()
        .baudrate(Hertz(115_200))
        .rx_fifo_size(MAX_CHUNK + 1024);
    // Installing the driver resets the TX FIFO: wait until the log lines in it are sent.
    unsafe { esp_idf_svc::sys::uart_wait_tx_idle_polling(0) };
    let uart = UartDriver::new(uart, tx, rx, Option::<AnyIOPin>::None, Option::<AnyIOPin>::None, &config)?;

    std::thread::Builder::new()
        .name("serial_ota".into())
        .stack_size(8192)
        .spawn(move || {
            let _ = ready.send(());
            listen(&uart);
        })?;
    Ok(ready_rx.recv_timeout(Duration::from_secs(2)).is_ok())
}

/// Marks the running app valid if it is still pending verification. Call it only when the
/// update path runs (`start` returned true), so that a broken app rolls back.
pub fn confirm_running_app(update_path_ok: bool) -> anyhow::Result<()> {
    let running = take_ota()?.get_running_slot()?;
    if running.state != SlotState::Unverified {
        return Ok(());
    }
    if update_path_ok {
        take_ota()?.mark_running_slot_valid()?;
        log::info!("self-test passed, app marked valid");
    } else {
        log::error!("serial update path did not start; app NOT marked valid, a reset rolls back");
    }
    Ok(())
}

/// Running slot and its state, for example "ota_0 Valid".
pub fn running_slot() -> String {
    take_ota()
        .and_then(|o| Ok(o.get_running_slot()?))
        .map(|s| format!("{} {:?}", s.label, s.state))
        .unwrap_or_else(|e| format!("? ({e})"))
}

fn reply(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn ticks(ms: u64) -> u32 {
    TickType::new_millis(ms).ticks()
}

/// Reads one text line (without `\r` and `\n`). Returns None on timeout or a too long line.
fn read_line(uart: &UartDriver, timeout_ms: u64) -> Option<String> {
    let mut line = Vec::with_capacity(64);
    let mut b = [0u8; 1];
    loop {
        match uart.read(&mut b, ticks(timeout_ms)) {
            Ok(1) => match b[0] {
                b'\n' => return String::from_utf8(line).ok(),
                b'\r' => {}
                c if line.len() < MAX_LINE => line.push(c),
                _ => return None,
            },
            _ => return None,
        }
    }
}

/// Fills `buf`. Returns false if no byte comes for `idle_ms`.
fn read_exact(uart: &UartDriver, buf: &mut [u8], idle_ms: u64) -> bool {
    let mut n = 0;
    while n < buf.len() {
        match uart.read(&mut buf[n..], ticks(idle_ms)) {
            Ok(0) | Err(_) => return false,
            Ok(k) => n += k,
        }
    }
    true
}

fn listen(uart: &UartDriver) {
    loop {
        // Wait without a limit for the next command.
        let Some(line) = read_line(uart, 60_000) else { continue };
        let mut words = line.split_whitespace();
        let cmd = words.next();
        // Any known command keeps the device awake; SLEEP lets it sleep again.
        if matches!(cmd, Some("PING" | "REBOOT" | "OTA" | "STAY")) {
            STAY_AWAKE.store(true, Ordering::Relaxed);
        }
        match cmd {
            Some("STAY") => reply("#STAY"),
            Some("SLEEP") => {
                reply("#SLEEP");
                STAY_AWAKE.store(false, Ordering::Relaxed);
            }
            Some("PING") => {
                let id = BUILD_ID.get().copied().unwrap_or("?");
                reply(&format!("#PONG {id} {}", running_slot()));
            }
            Some("REBOOT") => {
                reply("#REBOOT");
                std::thread::sleep(Duration::from_millis(200));
                unsafe { esp_idf_svc::sys::esp_restart() };
            }
            Some("OTA") => {
                let size = words.next().and_then(|s| s.parse::<usize>().ok());
                let crc = words.next().and_then(|s| u32::from_str_radix(s, 16).ok());
                let (Some(size), Some(crc)) = (size, crc) else {
                    reply("#OTA ERR usage: OTA <size> <crc32 hex>");
                    continue;
                };
                if UPDATE_ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed).is_err() {
                    reply("#OTA ERR another update runs");
                    continue;
                }
                match update(uart, size, crc) {
                    Ok(()) => {
                        reply("#OTA DONE");
                        std::thread::sleep(Duration::from_millis(200));
                        unsafe { esp_idf_svc::sys::esp_restart() };
                    }
                    Err(e) => {
                        reply(&format!("#OTA ERR {e}"));
                        let _ = uart.clear_rx();
                    }
                }
                UPDATE_ACTIVE.store(false, Ordering::Relaxed);
            }
            _ => {
                if let Some(answer) = APP_HANDLER.get().and_then(|h| h(&line)) {
                    STAY_AWAKE.store(true, Ordering::Relaxed);
                    reply(&answer);
                }
            }
        }
    }
}

/// EspOta allows one instance at a time: take it only for a short time, with this function.
pub fn take_ota() -> anyhow::Result<EspOta> {
    for _ in 0..50 {
        if let Ok(o) = EspOta::new() {
            return Ok(o);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    anyhow::bail!("EspOta is in use")
}

fn update(uart: &UartDriver, size: usize, expected_crc: u32) -> anyhow::Result<()> {
    let mut ota = take_ota()?;
    let target = ota.get_update_slot()?;
    // esp_ota_begin rejects an image that is larger than the slot.
    anyhow::ensure!(size > 0, "bad size {size}");
    log::info!("update: {size} bytes to slot {}", target.label);

    // Erases `size` bytes (rounded up to 4 KB sectors) before it returns.
    let mut upd = ota.initiate_update_with_known_size(size)?;
    let _ = uart.clear_rx();
    reply(&format!("#OTA READY {MAX_CHUNK}"));

    let mut offset = 0usize;
    let mut total = crc32fast::Hasher::new();
    let mut buf = vec![0u8; MAX_CHUNK];
    while offset < size {
        let mut hdr = [0u8; 4];
        if !read_exact(uart, &mut hdr, CHUNK_TIMEOUT_MS) {
            anyhow::bail!("timeout at offset {offset}");
        }
        let len = u32::from_le_bytes(hdr) as usize;
        if len == 0 || len > MAX_CHUNK || offset + len > size {
            // Lost sync: drop what is in the buffer and ask for the chunk again.
            std::thread::sleep(Duration::from_millis(BYTE_TIMEOUT_MS));
            let _ = uart.clear_rx();
            reply(&format!("#OTA RETRY {offset}"));
            continue;
        }
        let chunk = &mut buf[..len];
        let mut crc = [0u8; 4];
        if !read_exact(uart, chunk, BYTE_TIMEOUT_MS) || !read_exact(uart, &mut crc, BYTE_TIMEOUT_MS) {
            let _ = uart.clear_rx();
            reply(&format!("#OTA RETRY {offset}"));
            continue;
        }
        if crc32fast::hash(chunk) != u32::from_le_bytes(crc) {
            let _ = uart.clear_rx();
            reply(&format!("#OTA RETRY {offset}"));
            continue;
        }
        upd.write(chunk)?;
        total.update(chunk);
        offset += len;
        reply(&format!("#OTA OK {offset}"));
    }

    let crc = total.finalize();
    anyhow::ensure!(crc == expected_crc, "image CRC {crc:08x}, expected {expected_crc:08x}");
    // esp_ota_end checks the image (header, segments, SHA-256), then the boot slot is set.
    upd.complete()?;
    log::info!("update: slot {} is the new boot slot", target.label);
    Ok(())
}

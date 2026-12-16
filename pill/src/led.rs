//! Status LED (GPIO18, active low): short signals for events that a user waits for.
//!
//! | Signal | Meaning |
//! |---|---|
//! | Fast blink (5 Hz) | A firmware update runs (BLE or serial) |
//! | Slow blink (1 Hz) | The BLE pairing window is open: `pair` works now |
//! | 3 short flashes | A new bond was made |
//! | 1 short flash | Settings stored (BLE or serial), or a command done |
//! | 2 short flashes | Wi-Fi test after a plug-in: report sent |
//! | 1 long flash (1.5 s) | Wi-Fi test after a plug-in: report failed (see `status`, `wifi`) |
//!
//! Otherwise the LED is off: it costs battery. Events take priority over the blinks.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use esp_idf_svc::hal::gpio::{Output, OutputPin, PinDriver};

#[derive(Clone, Copy, Debug)]
pub enum Signal {
    Bonded,
    Ack,
    WifiOk,
    WifiFailed,
}

impl Signal {
    /// (on ms, off ms) steps.
    fn steps(self) -> &'static [(u64, u64)] {
        match self {
            Signal::Bonded => &[(100, 150), (100, 150), (100, 600)],
            Signal::Ack => &[(150, 600)],
            Signal::WifiOk => &[(150, 200), (150, 800)],
            Signal::WifiFailed => &[(1500, 800)],
        }
    }
}

static TX: OnceLock<Mutex<Sender<Signal>>> = OnceLock::new();

/// Shows a signal. Does nothing before [`start`].
pub fn signal(s: Signal) {
    if let Some(tx) = TX.get() {
        let _ = tx.lock().unwrap().send(s);
    }
}

/// Takes the LED pin and starts the LED thread. `updating` and `pairing` are read about
/// every 100 ms for the blinks.
pub fn start(pin: impl OutputPin + 'static, updating: fn() -> bool, pairing: fn() -> bool) -> anyhow::Result<()> {
    let mut led = PinDriver::output(pin)?;
    led.set_high()?; // off
    let (tx, rx) = mpsc::channel();
    let _ = TX.set(Mutex::new(tx));
    std::thread::Builder::new()
        .name("led".into())
        .stack_size(2048)
        .spawn(move || run(led, rx, updating, pairing))?;
    Ok(())
}

fn run(mut led: PinDriver<'static, Output>, rx: Receiver<Signal>, updating: fn() -> bool, pairing: fn() -> bool) {
    let mut on = |v: bool| {
        let _ = if v { led.set_low() } else { led.set_high() };
    };
    let mut tick: u32 = 0;
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(s) => {
                on(false);
                std::thread::sleep(Duration::from_millis(200));
                for &(on_ms, off_ms) in s.steps() {
                    on(true);
                    std::thread::sleep(Duration::from_millis(on_ms));
                    on(false);
                    std::thread::sleep(Duration::from_millis(off_ms));
                }
                tick = 0;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                tick = tick.wrapping_add(1);
                if updating() {
                    on(tick % 2 == 0); // 100 ms on, 100 ms off
                } else if pairing() {
                    on(tick % 10 < 2); // 200 ms on, 800 ms off
                } else {
                    on(false);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

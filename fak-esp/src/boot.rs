//! The boot steps every device runs, in order, for the device's `main`.
//!
//! This module is the one exception to two rules of the crate.
//! It takes the peripheral singletons (`Peripherals`, `EspSystemEventLoop`, `EspDefaultNvsPartition`), and it restarts the device when a step fails.
//! Only a device's `main` calls it, and no other module calls it.
//!
//! The order matters, because each step needs the one before it to report its own failure:
//!
//! 1. [`start`] installs the logger and takes the peripherals. A failure here can only be logged.
//! 2. The device builds its buzzer from the peripherals, and restarts with [`restart::fail_early`] if that fails.
//! 3. [`screen`] brings up the display. A failure here sounds its code on the buzzer.
//! 4. [`debug_targets`] and [`network`](fn@network) run with the display up, so their failures show and sound the code.
//!
//! The buzzer type, the display pins and the brightness belong to the device, so the device builds them and passes them in.
//!
//! ```no_run
//! # use esp_idf_svc::hal::task::block_on;
//! # use fak_esp::{boot, buzzer::PassiveBuzzer, display::tm1637::{Brightness, Tm1637Screen}, network, restart};
//! # fn device(config: &network::Config<'_>) {
//! let peripherals = boot::start();
//! let mut buzzer = PassiveBuzzer::new(
//!     peripherals.ledc.timer0,
//!     peripherals.ledc.channel0,
//!     peripherals.pins.gpio10,
//! )
//! .unwrap_or_else(|e| restart::fail_early(e));
//! let mut screen = boot::screen(
//!     &mut buzzer,
//!     Tm1637Screen::new(peripherals.pins.gpio5, peripherals.pins.gpio6, Brightness::L5),
//! );
//! boot::debug_targets(&mut screen, &mut buzzer, &["my_device"]);
//! let network = boot::network(&mut screen, &mut buzzer, config, peripherals.modem);
//! # }
//! ```

use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    hal::{modem::Modem, peripherals::Peripherals, task::block_on},
    nvs::EspDefaultNvsPartition,
};
use fak_core::{
    fault::{BootFault, Fault, HasFault},
    morse::Beeper,
    readout::Readout,
};

use crate::{
    display::{self, Draw},
    logging,
    network::{self, Network},
    restart,
};

/// Links the runtime patches, installs the logger and takes the peripherals.
///
/// Call it first in `main`, once.
/// The display needs pins from the peripherals, so a failure to take them can only be logged (`E-02`).
///
/// # Panics
///
/// Panics if a logger is already installed, for example on a second call.
#[must_use]
pub fn start() -> Peripherals {
    // Without this call, some runtime patches of esp-idf-sys might not link.
    // See https://github.com/esp-rs/esp-idf-template/issues/71
    esp_idf_svc::sys::link_patches();
    // It can't fail, so it goes first and every later failure is logged.
    logging::install();
    // The singleton makes sure no two pieces of code drive the same pin.
    Peripherals::take().unwrap_or_else(|e| {
        restart::fail_early_with_code(
            Fault::Boot(BootFault::Peripherals),
            &anyhow::Error::new(e).context("taking the peripherals"),
        )
    })
}

/// Waits for the display to come up, then shows that there is no reading yet.
///
/// `init` is the device's display constructor, such as `Tm1637Screen::new(...)`.
/// The display can't show its own failure, so that failure sounds its code on `buzzer`.
pub fn screen<S, E>(buzzer: &mut impl Beeper, init: impl Future<Output = Result<S, E>>) -> S
where
    S: Draw,
    E: HasFault + Into<anyhow::Error>,
{
    let mut screen = block_on(init).unwrap_or_else(|e| restart::fail_sounding(buzzer, e));
    display::show_blocking(&mut screen, Readout::NoReading);
    screen
}

/// Sets every module in [`logging::MODULES`] and every target in `device_targets` to Debug level.
///
/// `device_targets` are the device's own log targets, such as the binary's crate name.
/// Log lines before this call print only warnings and errors.
pub fn debug_targets(screen: &mut impl Draw, buzzer: &mut impl Beeper, device_targets: &[&str]) {
    let targets = logging::MODULES.iter().chain(device_targets).copied();
    if let Err(e) = logging::set_debug_targets(targets) {
        restart::fail(screen, buzzer, e);
    }
}

/// Takes the system event loop and the default NVS partition, then runs [`network::setup`].
///
/// NVS holds the RF calibration data that the WiFi driver reads.
/// See [`network::setup`] for what the returned [`Network`] holds.
pub fn network(
    screen: &mut impl Draw,
    buzzer: &mut impl Beeper,
    config: &network::Config<'_>,
    modem: Modem<'static>,
) -> &'static mut Network {
    let sysloop = EspSystemEventLoop::take().unwrap_or_else(|e| {
        restart::fail_with_code(
            screen,
            buzzer,
            Fault::Boot(BootFault::EventLoop),
            &anyhow::Error::new(e).context("taking the system event loop"),
        )
    });
    let nvs = EspDefaultNvsPartition::take().unwrap_or_else(|e| {
        restart::fail_with_code(
            screen,
            buzzer,
            Fault::Boot(BootFault::Nvs),
            &anyhow::Error::new(e).context("taking the default NVS partition"),
        )
    });
    network::setup(config, modem, sysloop, Some(nvs))
        .unwrap_or_else(|e| restart::fail(screen, buzzer, e))
}

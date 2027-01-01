//! The boot steps every device runs, in order, for the device's `main`.
//!
//! This module is the one exception to two rules of the crate.
//! It takes the peripheral singletons (`Peripherals`, `EspSystemEventLoop`, `EspDefaultNvsPartition`), and it restarts the device when a step fails.
//! Only a device's `main` calls it, and no other module calls it.
//!
//! The order matters, because each step needs the one before it to report its own failure:
//!
//! 1. [`start`] installs the logger, sets the log levels and takes the peripherals. A failure here can only be logged.
//! 2. The device builds its buzzer from the peripherals, and restarts with [`restart::fail_early`] if that fails.
//! 3. [`screen`] brings up the display. A failure here sounds its code on the buzzer.
//! 4. [`nvs`] takes the flash storage for settings, which the network and the device share.
//! 5. [`network`](fn@network) runs with the display up, so its failures show and sound the code.
//!
//! The buzzer type, the display pins and the brightness belong to the device, so the device builds them and passes them in.
//!
//! ```no_run
//! # use esp_idf_svc::hal::task::block_on;
//! # use fak_esp::{boot, buzzer::PassiveBuzzer, display::tm1637::{Brightness, Tm1637Screen}, network, restart};
//! # fn device(config: &network::Config<'_>) {
//! let peripherals = boot::start(&["my_device"]);
//! let mut buzzer = PassiveBuzzer::new(
//!     peripherals.ledc.timer0,
//!     peripherals.ledc.channel0,
//!     peripherals.pins.gpio10,
//!     2700,
//! )
//! .unwrap_or_else(|e| restart::fail_early(e));
//! let mut screen = boot::screen(
//!     &mut buzzer,
//!     Tm1637Screen::new(peripherals.pins.gpio5, peripherals.pins.gpio6, Brightness::L5),
//! );
//! let nvs = boot::nvs(&mut screen, &mut buzzer);
//! let network = boot::network(&mut screen, &mut buzzer, config, peripherals.modem, nvs);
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
/// The logger prints Debug lines for every module in [`logging::MODULES`] and every target in `device_targets`,
/// the device's own log targets, such as the binary's crate name.
/// Every other target prints only warnings and errors.
/// The display needs pins from the peripherals, so a failure to take them can only be logged (`E-01`).
///
/// # Panics
///
/// Panics if a logger is already installed, for example on a second call.
#[must_use]
pub fn start(device_targets: &[&str]) -> Peripherals {
    // Without this call, some runtime patches of esp-idf-sys might not link.
    // See https://github.com/esp-rs/esp-idf-template/issues/71
    esp_idf_svc::sys::link_patches();
    // It can't fail, so it goes first and every later failure is logged.
    logging::install(device_targets);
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

/// Takes the default NVS partition, the flash storage for small settings. Call it once.
/// Clone the result to share it: the WiFi driver keeps its RF calibration data there, and [`SettingsStore`](crate::device_config::SettingsStore) the device's settings.
pub fn nvs(screen: &mut impl Draw, buzzer: &mut impl Beeper) -> EspDefaultNvsPartition {
    EspDefaultNvsPartition::take().unwrap_or_else(|e| {
        restart::fail_with_code(
            screen,
            buzzer,
            Fault::Boot(BootFault::Nvs),
            &anyhow::Error::new(e).context("taking the default NVS partition"),
        )
    })
}

/// Takes the system event loop, then runs [`network::setup`].
///
/// `nvs` comes from [`nvs`].
/// See [`network::setup`] for what the returned [`Network`] holds.
pub fn network(
    screen: &mut impl Draw,
    buzzer: &mut impl Beeper,
    config: &network::Config<'_>,
    modem: Modem<'static>,
    nvs: EspDefaultNvsPartition,
) -> &'static mut Network {
    let sysloop = EspSystemEventLoop::take().unwrap_or_else(|e| {
        restart::fail_with_code(
            screen,
            buzzer,
            Fault::Boot(BootFault::EventLoop),
            &anyhow::Error::new(e).context("taking the system event loop"),
        )
    });
    network::setup(config, modem, sysloop, Some(nvs))
        .unwrap_or_else(|e| restart::fail(screen, buzzer, e))
}

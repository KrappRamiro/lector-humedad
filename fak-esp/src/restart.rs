//! Restart of the device after a failure it can't recover from.
//!
//! The library never calls these functions.
//! Every library function returns an error, and only the device's `main` calls them.

use core::fmt::Debug;

use esp_idf_svc::hal::delay::FreeRtos;
use fak_core::{fault::Fault, readout::Readout};

use crate::display::{self, Draw};

/// On a fail, logs why, waits 10s, and restarts the board
pub fn fail_and_restart(reason: &dyn Debug) -> ! {
    log::error!("restarting: {reason:?}");
    //TODO: Buzzer sounds go here
    FreeRtos::delay_ms(10_000);
    esp_idf_svc::hal::reset::restart()
}

/// For a failure before the display is up: logs the code and `reason`, then restarts.
///
/// Pass an `anyhow::Error` as `reason`: its `Debug` prints the whole cause chain.
pub fn fail_early(fault: Fault, reason: &dyn Debug) -> ! {
    fail_and_restart(&format_args!("failed with code {fault}: {reason:?}"))
}

/// For a failure once the display is up: shows the code on `screen`, then does the same as [`fail_early`].
pub fn fail(screen: &mut impl Draw, fault: Fault, reason: &dyn Debug) -> ! {
    display::show_blocking(screen, Readout::Fault(fault));
    fail_early(fault, reason)
}

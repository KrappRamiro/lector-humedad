//! Restart of the device after a failure it can't recover from.
//!
//! Before the restart, the device sounds the code in Morse on a buzzer, three times (see [`fak_core::morse`]).
//! [`fail`] also shows the code on the display first.
//! A device without a buzzer passes [`NoBeeper`](fak_core::morse::NoBeeper), and the same time passes in silence.
//!
//! The library never calls these functions.
//! Every library function returns an error, and only the device's `main` calls them.

use core::fmt::Debug;

use esp_idf_svc::hal::delay::FreeRtos;
use fak_core::{
    fault::Fault,
    morse::{self, Beeper, NoBeeper},
    readout::Readout,
};

use crate::display::{self, Draw};

/// The shortest time from a failure to the restart, in milliseconds.
/// A device that fails on every boot restarts at most once per pause, so the log and the code stay readable.
/// Codes that take longer to sound wait until their Morse ends.
const MIN_PAUSE_MS: u32 = 10_000;

/// For a failure before the buzzer and the display are up: logs the code and `reason`, waits, then restarts.
///
/// Pass an `anyhow::Error` as `reason`: its `Debug` prints the whole cause chain.
pub fn fail_early(fault: Fault, reason: &dyn Debug) -> ! {
    fail_sounding(&mut NoBeeper, fault, reason)
}

/// For a failure once the buzzer is up but the display isn't: logs, sounds the code on `buzzer`, then restarts.
///
/// The restart comes after the third repetition, and never before [`MIN_PAUSE_MS`].
/// A buzzer error is logged, and the restart still happens after the pause.
pub fn fail_sounding(buzzer: &mut impl Beeper, fault: Fault, reason: &dyn Debug) -> ! {
    log::error!("restarting: failed with code {fault}: {reason:?}");
    let mut waited_ms: u32 = 0;
    let wait = |ms| {
        FreeRtos::delay_ms(ms);
        waited_ms = waited_ms.saturating_add(ms);
    };
    if let Err(e) = morse::play(buzzer, morse::steps(fault), wait) {
        log::error!("sounding {fault} on the buzzer: {e:?}");
    }
    FreeRtos::delay_ms(MIN_PAUSE_MS.saturating_sub(waited_ms));
    esp_idf_svc::hal::reset::restart()
}

/// For a failure once the display is up: shows the code on `screen`, then does the same as [`fail_sounding`].
pub fn fail(
    screen: &mut impl Draw,
    buzzer: &mut impl Beeper,
    fault: Fault,
    reason: &dyn Debug,
) -> ! {
    display::show_blocking(screen, Readout::Fault(fault));
    fail_sounding(buzzer, fault, reason)
}

//! Restart of the device after a failure it can't recover from.
//!
//! Before the restart, the device sounds the code in Morse on a buzzer, three times (see [`fak_core::morse`]).
//! [`fail`] also shows the code on the display first.
//! A device without a buzzer passes [`NoBeeper`], and the same time passes in silence.
//!
//! Each function comes in two forms:
//!
//! - [`fail_on`], [`fail_sounding_on`] and [`fail_early_on`] take an error that implements [`HasFault`], as every public error of this crate does.
//!   They read the code from the error and log it with its cause chain, as the `Debug` of an `anyhow::Error`.
//! - [`fail`], [`fail_sounding`] and [`fail_early`] take the code and the reason apart.
//!   Use them for an error that has no code of its own, such as the `EspError` of a peripheral singleton, with an `anyhow::Error` and a context message as the reason.
//!
//! Outside [`boot`](crate::boot), the library never calls these functions.
//! Every other library function returns an error, and the device's `main` decides.

use core::fmt::Debug;

use esp_idf_svc::hal::delay::FreeRtos;
use fak_core::{
    fault::{Fault, HasFault},
    morse::{self, Beeper, NoBeeper},
    readout::Readout,
};

use crate::display::{self, Draw};

/// The shortest time from a failure to the restart, in milliseconds.
/// A device that fails on every boot restarts at most once per pause, so the log and the code stay readable.
/// Codes that take longer to sound wait until their Morse ends.
pub const MIN_PAUSE_MS: u32 = 10_000;

/// For a failure before the buzzer and the display are up: logs the code and `reason`, waits, then restarts.
///
/// `reason` is logged with `{:?}`.
/// Pass an `anyhow::Error`, whose `Debug` prints the whole cause chain.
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

/// [`fail_early`] for an error that carries its own code.
pub fn fail_early_on(error: impl HasFault + Into<anyhow::Error>) -> ! {
    let fault = error.fault();
    let reason: anyhow::Error = error.into();
    fail_early(fault, &reason)
}

/// [`fail_sounding`] for an error that carries its own code.
pub fn fail_sounding_on(buzzer: &mut impl Beeper, error: impl HasFault + Into<anyhow::Error>) -> ! {
    let fault = error.fault();
    let reason: anyhow::Error = error.into();
    fail_sounding(buzzer, fault, &reason)
}

/// [`fail`] for an error that carries its own code.
pub fn fail_on(
    screen: &mut impl Draw,
    buzzer: &mut impl Beeper,
    error: impl HasFault + Into<anyhow::Error>,
) -> ! {
    let fault = error.fault();
    let reason: anyhow::Error = error.into();
    fail(screen, buzzer, fault, &reason)
}

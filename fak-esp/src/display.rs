//! Drawing readouts on a numeric screen.
//!
//! [`Draw`] is the screen side, and [`display_loop`] keeps a screen in sync with a gauge.
//! The TM1637 driver lives in `display::tm1637`, behind the `tm1637` feature.

use embassy_time::{Duration, Timer};
use esp_idf_svc::hal::task::block_on;
use fak_core::{
    gauge::Gauge,
    readout::{NumericScreen, Readout, readout_for},
};

#[cfg(feature = "tm1637")]
pub mod tm1637;

/// How often the display loop checks the gauge for a new readout.
const REFRESH_INTERVAL: Duration = Duration::from_millis(100);

/// A screen the firmware can draw a [`Readout`] on.
#[expect(
    async_fn_in_trait,
    reason = "every caller runs the future on one thread under block_on, so it never needs Send"
)]
pub trait Draw: NumericScreen {
    /// What a failed write returns.
    type Error: core::fmt::Debug;

    /// Draws `readout` on the screen.
    ///
    /// # Errors
    ///
    /// Returns the driver error when the write to the screen fails.
    async fn show(&mut self, readout: Readout<Self::Number>) -> Result<(), Self::Error>;
}

/// Draws the gauge's latest reading on `screen`, forever.
/// Writes to the screen only when the readout changes.
/// A failed write is logged once, and the loop keeps retrying.
pub async fn display_loop<S: Draw>(gauge: &dyn Gauge, screen: &mut S) {
    let mut last_drawn: Option<Readout<S::Number>> = None;
    let mut failing = false;
    loop {
        let readout = readout_for::<S>(gauge.latest());
        if last_drawn == Some(readout) {
            Timer::after(REFRESH_INTERVAL).await;
            continue;
        }
        match screen.show(readout).await {
            Ok(()) => {
                if failing {
                    log::warn!("Display recovered");
                    failing = false;
                }
                last_drawn = Some(readout);
            }
            Err(e) => {
                if !failing {
                    log::warn!("Display write failed: {e:?}");
                    failing = true;
                }
                last_drawn = None;
            }
        }
        Timer::after(REFRESH_INTERVAL).await;
    }
}

/// Draws `readout` once, outside the task array, and logs a failure.
/// For setup faults, before the tasks run.
pub fn show_blocking<S: Draw>(screen: &mut S, readout: Readout<S::Number>) {
    if let Err(e) = block_on(screen.show(readout)) {
        log::warn!("Display write failed: {e:?}");
    }
}

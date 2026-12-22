//! Logger setup for the device.
//!
//! Call [`install`] first in `main`, before anything logs.
//! Then call [`set_debug_targets`] with [`MODULES`], plus any target of the binary, to print their debug lines.
//! Until the levels are set, ESP-IDF prints only the default levels, so earlier lines show only warnings and errors.

use esp_idf_svc::log::EspIdfLogFilter;
use esp_idf_svc::sys::EspError;
use fak_core::fault::{BootFault, Fault, HasFault};
use log::LevelFilter;
use thiserror::Error;

/// Modules of this crate that will print debug logs
pub const MODULES: &[&str] = &[
    "fak_esp::adc",
    "fak_esp::boot",
    "fak_esp::display",
    "fak_esp::display::tm1637",
    "fak_esp::logging",
    "fak_esp::mqtt",
    "fak_esp::network",
    "fak_esp::restart",
    "fak_esp::sntp",
    "fak_esp::tasks",
    "fak_esp::wifi",
];

// Log levels are global ESP-IDF state: `set_target_level` calls `esp_log_level_set`,
// so this filter controls the logger that `install` registers, even though it is a separate value.
// The filter caches the C string of each target, so it needs a home that lives for the whole program.
static FILTER: EspIdfLogFilter = EspIdfLogFilter::new();

/// a failure while setting a log level
#[derive(Debug, Error)]
pub enum LoggingError {
    /// ESP-IDF rejected the level of one target.
    #[error("setting the debug level of log target `{log_target}`")]
    SetLevel {
        /// The log target that failed.
        log_target: String,
        /// The error ESP-IDF returned.
        #[source]
        source: EspError,
    },
}

impl HasFault for LoggingError {
    /// The code this failure shows on the display.
    fn fault(&self) -> Fault {
        match self {
            Self::SetLevel { .. } => Fault::Boot(BootFault::LogLevels),
        }
    }
}

/// Installs the logger.
/// Call it once, BEFORE anything logs.
///
/// # Panics
///
/// Panics if a logger is already installed, for example on a second call.
pub fn install() {
    esp_idf_svc::log::init_from_esp_idf();
}

/// Sets every target in `targets` to Debug level.
///
/// # Errors
///
/// Returns [`LoggingError::SetLevel`] for the first target ESP-IDF rejects.
pub fn set_debug_targets<'a>(
    targets: impl IntoIterator<Item = &'a str>,
) -> Result<(), LoggingError> {
    for target in targets {
        FILTER
            .set_target_level(target, LevelFilter::Debug)
            .map_err(|source| LoggingError::SetLevel {
                log_target: target.to_owned(),
                source,
            })?;
    }
    Ok(())
}

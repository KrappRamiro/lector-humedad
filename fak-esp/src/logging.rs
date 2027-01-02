//! Logger setup for the device.
//!
//! `install`, which [`boot::start`](crate::boot::start) calls, registers the logger and sets [`MODULES`], plus the binary's own targets, to Debug level.
//! Every other target prints only the default levels, warnings and errors.

use esp_idf_svc::log::EspIdfLogFilter;
use log::LevelFilter;

/// Modules of this crate that will print debug logs
pub const MODULES: &[&str] = &[
    "fak_esp::adc",
    "fak_esp::boot",
    "fak_esp::device_config",
    "fak_esp::diagnostics",
    "fak_esp::display",
    "fak_esp::display::tm1637",
    "fak_esp::logging",
    "fak_esp::metrics",
    "fak_esp::mqtt",
    "fak_esp::network",
    "fak_esp::restart",
    "fak_esp::sntp",
    "fak_esp::sound",
    "fak_esp::switch",
    "fak_esp::tasks",
    "fak_esp::wifi",
];

// Log levels are global ESP-IDF state: `set_target_level` calls `esp_log_level_set`,
// so this filter controls the logger that `install` registers, even though it is a separate value.
// The filter caches the C string of each target, so it needs a home that lives for the whole program.
static FILTER: EspIdfLogFilter = EspIdfLogFilter::new();

/// Installs the logger, then sets every module in [`MODULES`] and every target in `device_targets` to Debug level.
/// Call it once, BEFORE anything logs.
///
/// `device_targets` are the binary's own log targets, such as its crate name.
/// A target that ESP-IDF rejects (one holding a NUL byte) logs a warning and keeps its default level.
/// The levels only change how much the device logs, so a rejected target doesn't stop the device.
///
/// # Panics
///
/// Panics if a logger is already installed, for example on a second call.
pub(crate) fn install(device_targets: &[&str]) {
    esp_idf_svc::log::init_from_esp_idf();
    for target in MODULES.iter().chain(device_targets) {
        if let Err(e) = FILTER.set_target_level(target, LevelFilter::Debug) {
            log::warn!("can't set the debug level of log target `{target}`: {e}");
        }
    }
}

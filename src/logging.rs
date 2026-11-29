/// Rust modules that should print Debug-level logs.
/// Everything else prints only warnings and errors (`CONFIG_LOG_DEFAULT_LEVEL_WARN` in
/// `sdkconfig.defaults`), so a new module has to be added here to show its `info` and `debug` logs.
/// ESP-IDF matches tags exactly, so `lector_humedad` does not cover submodules.
const DEBUG_TARGETS: &[&str] = &[
    "lector_humedad",
    "lector_humedad::display",
    "lector_humedad::logging",
    //"lector_humedad::moisture_sensor",
    "lector_humedad::restart",
    "lector_humedad::mqtt",
    "lector_humedad::wifi",
    "lector_humedad::sntp",
];

/// Installs the logger and sets each target level.
/// Call it once at boot.
pub fn init() -> anyhow::Result<()> {
    let logger = esp_idf_svc::log::init_from_esp_idf();
    for target in DEBUG_TARGETS {
        logger
            .filter()
            .set_target_level(target, log::LevelFilter::Debug)?;
    }
    Ok(())
}

//! Settings from `cfg.toml`, fixed at compile time.
//! `build.rs` checks the file and passes each value as an environment variable.

pub const WIFI_SSID: &str = env!("CFG_WIFI_SSID");
pub const WIFI_PASSWORD: &str = env!("CFG_WIFI_PASSWORD");
pub const MQTT_HOST: &str = env!("CFG_MQTT_HOST");
/// The broker port, parsed at compile time.
/// `build.rs` writes it from a `u16`, so a failed parse here is a bug in `build.rs`, and it stops the build.
pub const MQTT_PORT: u16 = match u16::from_str_radix(env!("CFG_MQTT_PORT"), 10) {
    Ok(port) => port,
    Err(_) => panic!("CFG_MQTT_PORT must be a u16: build.rs writes it from cfg.toml `mqtt_port`"),
};
pub const MQTT_PASSWORD: &str = env!("CFG_MQTT_PASSWORD");
pub const SNTP_SERVER: &str = env!("CFG_SNTP_SERVER");
/// Where the device is, or `None` if `cfg.toml` doesn't say it.
pub const ZONE: Option<&str> = option_env!("CFG_ZONE");
/// The package version and the Git commit.
pub const FIRMWARE_VERSION: &str = env!("FIRMWARE_VERSION");

//! Settings from `cfg.toml`, fixed at compile time.
//! `build.rs` checks the file and passes each value as an environment variable.

pub const WIFI_SSID: &str = env!("CFG_WIFI_SSID");
pub const WIFI_PASSWORD: &str = env!("CFG_WIFI_PASSWORD");
pub const MQTT_HOST: &str = env!("CFG_MQTT_HOST");
pub const MQTT_PORT: &str = env!("CFG_MQTT_PORT");
pub const MQTT_PASSWORD: &str = env!("CFG_MQTT_PASSWORD");
pub const SNTP_SERVER: &str = env!("CFG_SNTP_SERVER");

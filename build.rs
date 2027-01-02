//! build.rs runs on the machine that builds the code, before the firmware is compiled.
//! It is the only reader of cfg.toml: it checks the file with `fak_core::cfg` and hands each value to the
//! compiler as an environment variable, which src/config.rs reads with env!().

use fak_core::cfg::Cfg;
use serde::Deserialize;
use std::{env, fs, io, process::Command};

/// The SNTP server used when `cfg.toml` doesn't set `sntp_server`.
const DEFAULT_SNTP_SERVER: &str = "0.pool.ntp.org";

/// The MQTT broker port used when `cfg.toml` doesn't set `mqtt_port`.
const DEFAULT_MQTT_PORT: u16 = 1883;

/// The whole `cfg.toml` file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CfgFile {
    #[serde(rename = "lector-humedad")]
    lector_humedad: Config,
}

/// The `[lector-humedad]` table.
/// CI writes a `cfg.toml` with these keys in `rust_ci.yml`, so keep it in sync.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    wifi_ssid: String,
    wifi_password: String,
    mqtt_host: String,
    mqtt_port: Option<u16>,
    mqtt_password: String,
    sntp_server: Option<String>,
    zone: Option<String>,
}

/// The package version and the Git commit, for example `0.1.0+ae73651`.
/// Without Git or its history, such as in a source archive, it is the package version alone.
fn firmware_version() -> String {
    let package = env::var("CARGO_PKG_VERSION").expect("Cargo sets it for every build script");
    // Git adds a line to this file on every commit, checkout and rebase, so the commit in the version is never old.
    // It says nothing about changes that were not committed.
    if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
        println!("cargo::rerun-if-changed={log}");
    }
    match git(&["rev-parse", "--short", "HEAD"]) {
        Some(commit) => format!("{package}+{commit}"),
        None => package,
    }
}

/// What a Git command prints, or `None` if it fails.
fn git(arguments: &[&str]) -> Option<String> {
    let output = Command::new("git").args(arguments).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| text.trim().to_owned())
}

fn main() {
    // Run this script again whenever cfg.toml changes.
    // See https://doc.rust-lang.org/cargo/reference/build-scripts.html#rerun-if-changed
    println!("cargo::rerun-if-changed=cfg.toml");

    let text = match fs::read_to_string("cfg.toml") {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            panic!("cfg.toml is missing. Copy cfg.toml.example to cfg.toml and fill it in.")
        }
        Err(e) => panic!("cfg.toml can't be read: {e}"),
    };

    let config = toml::from_str::<CfgFile>(&text)
        .unwrap_or_else(|e| panic!("cfg.toml is invalid:\n{e}"))
        .lector_humedad;

    let cfg = Cfg {
        wifi_ssid: &config.wifi_ssid,
        wifi_password: &config.wifi_password,
        mqtt_host: &config.mqtt_host,
        // `u16` already rejects negative numbers and values above 65535 while the file is parsed.
        mqtt_port: config.mqtt_port.unwrap_or(DEFAULT_MQTT_PORT),
        mqtt_password: &config.mqtt_password,
        sntp_server: config.sntp_server.as_deref().unwrap_or(DEFAULT_SNTP_SERVER),
        zone: config.zone.as_deref(),
    };
    // Checking here turns a bad value into a build error instead of a boot loop on the device.
    cfg.check().unwrap_or_else(|e| panic!("cfg.toml: {e}"));

    // `src/config.rs` reads each variable with `env!`.
    // See https://doc.rust-lang.org/cargo/reference/build-scripts.html#rustc-env
    println!("cargo::rustc-env=CFG_WIFI_SSID={}", cfg.wifi_ssid);
    println!("cargo::rustc-env=CFG_WIFI_PASSWORD={}", cfg.wifi_password);
    println!("cargo::rustc-env=CFG_MQTT_HOST={}", cfg.mqtt_host);
    println!("cargo::rustc-env=CFG_MQTT_PORT={}", cfg.mqtt_port);
    println!("cargo::rustc-env=CFG_MQTT_PASSWORD={}", cfg.mqtt_password);
    println!("cargo::rustc-env=CFG_SNTP_SERVER={}", cfg.sntp_server);
    // Without a zone the variable is not set, and `option_env!` gives `None`.
    if let Some(zone) = cfg.zone {
        println!("cargo::rustc-env=CFG_ZONE={zone}");
    }
    println!("cargo::rustc-env=FIRMWARE_VERSION={}", firmware_version());

    embuild::espidf::sysenv::output();
}

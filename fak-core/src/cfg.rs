//! The rules that the values in `cfg.toml` must follow.
//!
//! `build.rs` calls [`Cfg::check`], so a bad value fails the build instead of restarting the device in a loop.
//! The rules live here, not in `build.rs`, because a build script can't have tests.

use crate::host::is_bare_host;
use thiserror::Error;

/// The most bytes an SSID can have: the WiFi driver stores it in 32.
const SSID_MAX_BYTES: usize = 32;

/// The most bytes a zone can have, so `meta/identity` stays small.
const ZONE_MAX_BYTES: usize = 64;

/// The values of `cfg.toml`, with the defaults already filled in.
#[derive(Debug, Clone, Copy)]
pub struct Cfg<'a> {
    /// The name of the WiFi network.
    pub wifi_ssid: &'a str,
    /// The WPA2 passphrase of the WiFi network.
    pub wifi_password: &'a str,
    /// The host name or IP address of the MQTT broker.
    pub mqtt_host: &'a str,
    /// The TCP port of the MQTT broker.
    pub mqtt_port: u16,
    /// The password of the device's MQTT user.
    pub mqtt_password: &'a str,
    /// The host name or IP address of the time server.
    pub sntp_server: &'a str,
    /// Where the device is, for `meta/identity`. `None` leaves it out.
    pub zone: Option<&'a str>,
}

/// A value in `cfg.toml` that breaks a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CfgError {
    /// The value is an empty string.
    #[error("`{key}` can't be empty")]
    Empty {
        /// The key in `cfg.toml`.
        key: &'static str,
    },
    /// The value is still the one from `cfg.toml.example`.
    #[error("`{key}` can't be the placeholder {placeholder:?}")]
    Placeholder {
        /// The key in `cfg.toml`.
        key: &'static str,
        /// The value in `cfg.toml.example`.
        placeholder: &'static str,
    },
    /// The value holds a line break, which would end the `cargo::` instruction that carries it to the firmware.
    #[error("`{key}` can't contain a line break")]
    LineBreak {
        /// The key in `cfg.toml`.
        key: &'static str,
    },
    /// The SSID doesn't fit in the WiFi driver.
    #[error("`wifi_ssid` can't be longer than {SSID_MAX_BYTES} bytes")]
    SsidTooLong,
    /// The zone is too long for `meta/identity`.
    #[error("`zone` can't be longer than {ZONE_MAX_BYTES} bytes")]
    ZoneTooLong,
    /// The WiFi password can't be a WPA2 passphrase.
    #[error("`wifi_password` must have 8 to 63 characters")]
    WifiPasswordLength,
    /// Port 0 is not a port a broker can listen on.
    #[error("`mqtt_port` can't be 0")]
    PortZero,
    /// The value has a scheme, a port or a path, or isn't a valid host name.
    #[error(
        "`{key}` must be a bare hostname or IP address, without a scheme, port, path, or trailing dot"
    )]
    NotBareHost {
        /// The key in `cfg.toml`.
        key: &'static str,
    },
}

impl Cfg<'_> {
    /// Checks every rule, and stops at the first one that a value breaks.
    ///
    /// # Errors
    ///
    /// Returns the [`CfgError`] of the broken rule.
    pub fn check(&self) -> Result<(), CfgError> {
        for (key, value, placeholder) in [
            ("wifi_ssid", self.wifi_ssid, Some("your-ssid")),
            (
                "wifi_password",
                self.wifi_password,
                Some("your-wifi-password"),
            ),
            ("mqtt_host", self.mqtt_host, Some("your-mqtt-host")),
            (
                "mqtt_password",
                self.mqtt_password,
                Some("your-mqtt-password"),
            ),
            ("sntp_server", self.sntp_server, None),
        ]
        .into_iter()
        .chain(self.zone.map(|zone| ("zone", zone, None)))
        {
            if value.is_empty() {
                return Err(CfgError::Empty { key });
            }
            if let Some(placeholder) = placeholder.filter(|p| *p == value) {
                return Err(CfgError::Placeholder { key, placeholder });
            }
            if value.contains(['\n', '\r']) {
                return Err(CfgError::LineBreak { key });
            }
        }
        // `len` counts bytes, the same unit as both limits.
        if self.wifi_ssid.len() > SSID_MAX_BYTES {
            return Err(CfgError::SsidTooLong);
        }
        if self.zone.is_some_and(|zone| zone.len() > ZONE_MAX_BYTES) {
            return Err(CfgError::ZoneTooLong);
        }
        if !(8..=63).contains(&self.wifi_password.len()) {
            return Err(CfgError::WifiPasswordLength);
        }
        if self.mqtt_port == 0 {
            return Err(CfgError::PortZero);
        }
        // The broker URL is `mqtt://<host>:<port>`, so a scheme or a port in the host would build a URL that never connects.
        for (key, host) in [
            ("mqtt_host", self.mqtt_host),
            ("sntp_server", self.sntp_server),
        ] {
            if !is_bare_host(host) {
                return Err(CfgError::NotBareHost { key });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE_CFG: Cfg<'static> = Cfg {
        wifi_ssid: "home",
        wifi_password: "12345678",
        mqtt_host: "192.168.1.10",
        mqtt_port: 1883,
        mqtt_password: "secret",
        sntp_server: "0.pool.ntp.org",
        zone: Some("greenhouse-1/north-bed"),
    };

    /// The fixture with `value` in the text field `key`.
    fn with<'a>(key: &str, value: &'a str) -> Cfg<'a> {
        let mut cfg: Cfg<'a> = FIXTURE_CFG;
        *match key {
            "wifi_ssid" => &mut cfg.wifi_ssid,
            "wifi_password" => &mut cfg.wifi_password,
            "mqtt_host" => &mut cfg.mqtt_host,
            "mqtt_password" => &mut cfg.mqtt_password,
            "sntp_server" => &mut cfg.sntp_server,
            "zone" => cfg.zone.as_mut().expect("the fixture has a zone"),
            _ => panic!("no text field `{key}`"),
        } = value;
        cfg
    }

    const TEXT_KEYS: [&str; 6] = [
        "wifi_ssid",
        "wifi_password",
        "mqtt_host",
        "mqtt_password",
        "sntp_server",
        "zone",
    ];

    #[test]
    fn accepts_a_good_config() {
        assert_eq!(FIXTURE_CFG.check(), Ok(()));
    }

    #[test]
    fn rejects_an_empty_value() {
        for key in TEXT_KEYS {
            assert_eq!(with(key, "").check(), Err(CfgError::Empty { key }));
        }
    }

    #[test]
    fn rejects_a_line_break() {
        for key in TEXT_KEYS {
            for value in ["12345678\n", "1234\r5678"] {
                assert_eq!(with(key, value).check(), Err(CfgError::LineBreak { key }));
            }
        }
    }

    /// Reads the real example file, so a placeholder changed only there fails here.
    #[test]
    fn rejects_every_placeholder_of_the_example_file() {
        let example = include_str!("../../cfg.toml.example");
        let mut checked = 0;
        for line in example.lines().filter(|line| !line.starts_with('#')) {
            let Some((key, value)) = line.split_once(" = ") else {
                continue;
            };
            let error = with(key, value.trim_matches('"')).check().unwrap_err();
            assert!(
                matches!(error, CfgError::Placeholder { key: found, .. } if found == key),
                "{key}: {error}"
            );
            checked += 1;
        }
        assert_eq!(checked, 4, "values set in cfg.toml.example");
    }

    #[test]
    fn ssid_limit_counts_bytes() {
        assert_eq!(with("wifi_ssid", &"a".repeat(32)).check(), Ok(()));
        // 'ñ' is 2 bytes, so 17 of them are 34 bytes.
        for ssid in ["a".repeat(33), "ñ".repeat(17)] {
            assert_eq!(with("wifi_ssid", &ssid).check(), Err(CfgError::SsidTooLong));
        }
    }

    #[test]
    fn zone_is_optional() {
        let cfg = Cfg {
            zone: None,
            ..FIXTURE_CFG
        };
        assert_eq!(cfg.check(), Ok(()));
    }

    #[test]
    fn zone_limit_counts_bytes() {
        assert_eq!(with("zone", &"a".repeat(64)).check(), Ok(()));
        // 'ñ' is 2 bytes, so 33 of them are 66 bytes.
        for zone in ["a".repeat(65), "ñ".repeat(33)] {
            assert_eq!(with("zone", &zone).check(), Err(CfgError::ZoneTooLong));
        }
    }

    #[test]
    fn wifi_password_limits() {
        for (len, expected) in [
            (7, Err(CfgError::WifiPasswordLength)),
            (8, Ok(())),
            (63, Ok(())),
            (64, Err(CfgError::WifiPasswordLength)),
        ] {
            let password = "a".repeat(len);
            assert_eq!(
                with("wifi_password", &password).check(),
                expected,
                "{len} characters"
            );
        }
    }

    #[test]
    fn rejects_port_zero() {
        let cfg = Cfg {
            mqtt_port: 0,
            ..FIXTURE_CFG
        };
        assert_eq!(cfg.check(), Err(CfgError::PortZero));
    }

    /// The host rules have their own tests in [`crate::host`]; this checks that both keys use them.
    #[test]
    fn rejects_a_host_with_a_scheme_or_port() {
        for key in ["mqtt_host", "sntp_server"] {
            for host in ["mqtt://broker.local", "broker.local:1883"] {
                assert_eq!(with(key, host).check(), Err(CfgError::NotBareHost { key }));
            }
        }
    }
}

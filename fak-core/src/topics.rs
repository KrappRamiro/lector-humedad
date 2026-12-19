//! The device ID and the MQTT topics built from it.
//!
//! Every topic starts with `fak/v1/devices/{device_id}/`.
//! Build the [`DeviceId`] once from the WiFi MAC, then pass it to the topic functions.
//!
//! ```
//! use fak_core::topics::{
//!     DeviceId, availability_topic, command_name, command_topic, reading_topic,
//! };
//!
//! let id = DeviceId::from_mac([0xa1, 0xb2, 0xc3, 0xd4, 0xe5, 0xf6]);
//! assert_eq!(id.as_str(), "a1b2c3d4e5f6");
//!
//! assert_eq!(
//!     availability_topic(&id),
//!     "fak/v1/devices/a1b2c3d4e5f6/meta/availability"
//! );
//! assert_eq!(
//!     reading_topic(&id, "moisture-01"),
//!     "fak/v1/devices/a1b2c3d4e5f6/readings/moisture-01"
//! );
//!
//! // `command_name` is the reverse of `command_topic`, and it ignores other devices.
//! let topic = command_topic(&id, "calibrate");
//! assert_eq!(command_name(&id, &topic), Some("calibrate"));
//! assert_eq!(command_name(&id, "fak/v1/devices/other/commands/calibrate"), None);
//! ```

use core::fmt::Display;
use core::fmt::Write;

/// Identifies one device via its WiFi MAC as lowercase hex, without any separators at all.
/// The MQTT 3.1.1 specification (section 3.1.3.1) requires the broker to accept client IDs of 1 to 23 bytes with only 0-9a-zA-Z.
/// Any other character, including -, may be accepted by the broker, but it is not required to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceId(String);

impl DeviceId {
    /// Builds the ID from the 6 bytes of a MAC address, for example `a1b2c3d4e5f6`.
    #[must_use]
    pub fn from_mac(mac: [u8; 6]) -> Self {
        let mut id = String::with_capacity(12);
        for byte in mac {
            write!(id, "{byte:02x}").expect("Writing to an String cant fail");
        }
        Self(id)
    }

    /// The ID as a &str
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Topic where the device publishes `online` and its Last Will publishes `offline`
#[must_use]
pub fn availability_topic(device_id: &DeviceId) -> String {
    format!("fak/v1/devices/{device_id}/meta/availability")
}

/// Topic for one gauge's readings. `name` is the gauge's [`Gauge::name`](crate::gauge::Gauge::name)
#[must_use]
pub fn reading_topic(device_id: &DeviceId, name: &str) -> String {
    format!("fak/v1/devices/{device_id}/readings/{name}")
}

/// Topic of one command sent to the device, `fak/v1/devices/{device_id}/commands/{name}`.
#[must_use]
pub fn command_topic(device_id: &DeviceId, name: &str) -> String {
    format!("fak/v1/devices/{device_id}/commands/{name}")
}

/// Whether `name` can be a command name: not empty, and without `/`, `+` or `#`.
/// A `/` would add a topic level, and `+` or `#` would make the subscribe filter a wildcard.
#[must_use]
pub fn is_command_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '+', '#'])
}

/// The `{name}` segment of `topic` when it is a command topic of this device, else `None`.
/// An empty name, or a name that holds another `/`, is not a command.
#[must_use]
pub fn command_name<'t>(device_id: &DeviceId, topic: &'t str) -> Option<&'t str> {
    let name = topic
        .strip_prefix("fak/v1/devices/")?
        .strip_prefix(device_id.as_str())?
        .strip_prefix("/commands/")?;
    is_command_name(name).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    // {:02x}
    //   │││
    //   ││└─ x  : lowercase hexadecimal (X would be uppercase)
    //   │└── 2  : minimum width of 2 characters
    //   └─── 0  : pad with leading zeros, not spaces
    const FIXTURE_MAC: [u8; 6] = [0xa0, 0xb7, 0x65, 0x3f, 0x1c, 0x22];

    #[test]
    fn device_id_is_lowercase_hex_without_separators() {
        let id = DeviceId::from_mac(FIXTURE_MAC);
        assert_eq!(id.as_str(), "a0b7653f1c22");
    }

    #[test]
    fn device_id_keeps_leading_zeros() {
        let id = DeviceId::from_mac([0x0a, 0, 1, 2, 3, 4]);
        assert_eq!(id.as_str(), "0a0001020304");
    }

    #[test]
    fn device_id_displays_as_its_string() {
        let id = DeviceId::from_mac(FIXTURE_MAC);
        assert_eq!(format!("{id}"), id.as_str());
    }

    #[test]
    fn availability_topic_layout() {
        let id = DeviceId::from_mac(FIXTURE_MAC);
        assert_eq!(
            availability_topic(&id),
            "fak/v1/devices/a0b7653f1c22/meta/availability"
        );
    }

    #[test]
    fn reading_topic_layout() {
        let id = DeviceId::from_mac(FIXTURE_MAC);
        assert_eq!(
            reading_topic(&id, "moisture-01"),
            "fak/v1/devices/a0b7653f1c22/readings/moisture-01"
        );
    }

    #[test]
    fn command_topic_layout() {
        let id = DeviceId::from_mac(FIXTURE_MAC);
        assert_eq!(
            command_topic(&id, "ping"),
            "fak/v1/devices/a0b7653f1c22/commands/ping"
        );
    }

    #[test]
    fn command_name_round_trip() {
        let id = DeviceId::from_mac(FIXTURE_MAC);
        assert_eq!(command_name(&id, &command_topic(&id, "ping")), Some("ping"));
    }

    #[test]
    fn command_name_of_another_device_is_none() {
        let id = DeviceId::from_mac(FIXTURE_MAC);
        let other = DeviceId::from_mac([0, 0, 0, 0, 0, 1]);
        assert_eq!(command_name(&id, &command_topic(&other, "ping")), None);
    }

    #[test]
    fn command_name_of_a_readings_topic_is_none() {
        let id = DeviceId::from_mac(FIXTURE_MAC);
        assert_eq!(command_name(&id, &reading_topic(&id, "moisture-01")), None);
    }

    #[test]
    fn valid_command_names() {
        assert!(is_command_name("ping"));
        assert!(is_command_name("relay-on"));
    }

    #[test]
    fn invalid_command_names() {
        for name in ["", "led/on", "a+b", "#"] {
            assert!(!is_command_name(name), "{name:?}");
        }
    }

    #[test]
    fn command_name_empty_is_none() {
        let id = DeviceId::from_mac(FIXTURE_MAC);
        assert_eq!(command_name(&id, &command_topic(&id, "")), None);
    }

    #[test]
    fn command_name_with_extra_segment_is_none() {
        let id = DeviceId::from_mac(FIXTURE_MAC);
        assert_eq!(command_name(&id, &command_topic(&id, "ping/extra")), None);
    }
}

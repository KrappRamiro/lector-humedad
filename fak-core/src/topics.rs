//! The device ID and the MQTT topics built from it.
//!
//! Every topic starts with `fak/v1/devices/{device_id}/`.
//! Build the [`DeviceId`] once from the WiFi MAC, wrap it in a [`Topics`], and ask that for each topic.
//! The ID never changes while the device runs, so no topic function takes it as a parameter.
//!
//! ```
//! use fak_core::topics::{DeviceId, Topics};
//!
//! let topics = Topics::new(DeviceId::from_mac([0xa1, 0xb2, 0xc3, 0xd4, 0xe5, 0xf6]));
//! assert_eq!(topics.device_id().as_str(), "a1b2c3d4e5f6");
//!
//! assert_eq!(
//!     topics.availability(),
//!     "fak/v1/devices/a1b2c3d4e5f6/meta/availability"
//! );
//! assert_eq!(
//!     topics.reading("moisture-01"),
//!     "fak/v1/devices/a1b2c3d4e5f6/readings/moisture-01"
//! );
//!
//! // `parse_command` is the reverse of `command`, and it ignores other devices.
//! let topic = topics.command("pump");
//! assert_eq!(topics.parse_command(&topic), Some("pump"));
//! assert_eq!(topics.parse_command("fak/v1/devices/other/actionables/pump/command"), None);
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

/// The MQTT topics of one device.
/// It owns the [`DeviceId`], so each method needs only what changes from one call to the next.
/// Clone it where a closure or a thread needs its own copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topics {
    device_id: DeviceId,
}

impl Topics {
    /// Wraps the device ID.
    #[must_use]
    pub const fn new(device_id: DeviceId) -> Self {
        Self { device_id }
    }

    /// The device ID, for the places that need it as a plain string, such as the MQTT client ID.
    #[must_use]
    pub const fn device_id(&self) -> &DeviceId {
        &self.device_id
    }

    /// Topic where the device publishes `online` and its Last Will publishes `offline`
    #[must_use]
    pub fn availability(&self) -> String {
        format!("fak/v1/devices/{}/meta/availability", self.device_id)
    }

    /// Topic of the retained document that says what the device is.
    #[must_use]
    pub fn identity(&self) -> String {
        format!("fak/v1/devices/{}/meta/identity", self.device_id)
    }

    /// Topic of the retained document that lists the readings and the actionables of the device.
    #[must_use]
    pub fn capabilities(&self) -> String {
        format!("fak/v1/devices/{}/meta/capabilities", self.device_id)
    }

    /// Topic of the health of the device, such as its free memory. Its messages are not retained.
    #[must_use]
    pub fn metrics(&self) -> String {
        format!("fak/v1/devices/{}/meta/metrics", self.device_id)
    }

    /// Topic for one gauge's readings. `name` is the gauge's [`Gauge::name`](crate::gauge::Gauge::name)
    #[must_use]
    pub fn reading(&self, name: &str) -> String {
        format!("fak/v1/devices/{}/readings/{name}", self.device_id)
    }

    /// Topic where the device receives commands for one actionable, such as a pump:
    /// `fak/v1/devices/{device_id}/actionables/{actionable}/command`.
    #[must_use]
    pub fn command(&self, actionable: &str) -> String {
        format!(
            "fak/v1/devices/{}/actionables/{actionable}/command",
            self.device_id
        )
    }

    /// Topic where the device answers the commands of one actionable.
    #[must_use]
    pub fn result(&self, actionable: &str) -> String {
        format!(
            "fak/v1/devices/{}/actionables/{actionable}/result",
            self.device_id
        )
    }

    /// Topic of the retained message with the current state of one actionable.
    #[must_use]
    pub fn state(&self, actionable: &str) -> String {
        format!(
            "fak/v1/devices/{}/actionables/{actionable}/state",
            self.device_id
        )
    }

    /// Topic of the retained document with the settings someone wants the device to use.
    #[must_use]
    pub fn config_desired(&self) -> String {
        format!("fak/v1/devices/{}/config/desired", self.device_id)
    }

    /// Topic of the retained document where the device says which settings it uses.
    #[must_use]
    pub fn config_reported(&self) -> String {
        format!("fak/v1/devices/{}/config/reported", self.device_id)
    }

    /// The `{actionable}` segment of `topic` when it is a command topic of this device, else `None`.
    /// An empty segment, or one that holds another `/`, is not an actionable.
    #[must_use]
    pub fn parse_command<'t>(&self, topic: &'t str) -> Option<&'t str> {
        let actionable = topic
            .strip_prefix("fak/v1/devices/")?
            .strip_prefix(self.device_id.as_str())?
            .strip_prefix("/actionables/")?
            .strip_suffix("/command")?;
        is_actionable_id(actionable).then_some(actionable)
    }
}

/// Whether `id` can name an actionable: not empty, and without `/`, `+` or `#`.
/// A `/` would add a topic level, and `+` or `#` would make the subscribe filter a wildcard.
#[must_use]
pub const fn is_actionable_id(id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    // A `while` loop, because `for` and iterators are not allowed in a `const fn`.
    // Checking bytes is enough: in UTF-8 these ASCII bytes never appear inside another character.
    let mut remaining = id.as_bytes();
    while let [byte, rest @ ..] = remaining {
        if matches!(*byte, b'/' | b'+' | b'#') {
            return false;
        }
        remaining = rest;
    }
    true
}

/// The actionables a device has, each one a valid ID (see [`is_actionable_id`]).
///
/// [`ActionableIds::new`] is a `const fn`, so an invalid ID in a `const` fails the build instead of restarting the device.
///
/// ```
/// use fak_core::topics::ActionableIds;
///
/// const ACTIONABLES: ActionableIds = match ActionableIds::new(&["pump", "light"]) {
///     Some(ids) => ids,
///     None => panic!("an actionable ID is empty or holds `/`, `+` or `#`"),
/// };
/// assert_eq!(ACTIONABLES.ids(), ["pump", "light"]);
/// assert!(ActionableIds::new(&["led/on"]).is_none());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionableIds(&'static [&'static str]);

impl ActionableIds {
    /// No actionables: the device receives no commands.
    pub const NONE: Self = Self(&[]);

    /// The IDs in `ids`, or `None` if one of them is not valid.
    #[must_use]
    pub const fn new(ids: &'static [&'static str]) -> Option<Self> {
        let mut remaining = ids;
        while let [id, later_ids @ ..] = remaining {
            if !is_actionable_id(id) {
                return None;
            }
            remaining = later_ids;
        }
        Some(Self(ids))
    }

    /// The IDs, in the order given to [`ActionableIds::new`].
    #[must_use]
    pub const fn ids(self) -> &'static [&'static str] {
        self.0
    }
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

    fn fixture_topics() -> Topics {
        Topics::new(DeviceId::from_mac(FIXTURE_MAC))
    }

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
    fn topics_expose_their_device_id() {
        let topics = fixture_topics();
        assert_eq!(topics.device_id().as_str(), "a0b7653f1c22");
    }

    #[test]
    fn availability_topic_layout() {
        assert_eq!(
            fixture_topics().availability(),
            "fak/v1/devices/a0b7653f1c22/meta/availability"
        );
    }

    #[test]
    fn reading_topic_layout() {
        assert_eq!(
            fixture_topics().reading("moisture-01"),
            "fak/v1/devices/a0b7653f1c22/readings/moisture-01"
        );
    }

    #[test]
    fn command_topic_layout() {
        assert_eq!(
            fixture_topics().command("ping"),
            "fak/v1/devices/a0b7653f1c22/actionables/ping/command"
        );
    }

    #[test]
    fn result_and_state_topic_layout() {
        let topics = fixture_topics();
        assert_eq!(
            topics.result("pump"),
            "fak/v1/devices/a0b7653f1c22/actionables/pump/result"
        );
        assert_eq!(
            topics.state("pump"),
            "fak/v1/devices/a0b7653f1c22/actionables/pump/state"
        );
    }

    #[test]
    fn meta_topic_layout() {
        let topics = fixture_topics();
        assert_eq!(
            topics.identity(),
            "fak/v1/devices/a0b7653f1c22/meta/identity"
        );
        assert_eq!(
            topics.capabilities(),
            "fak/v1/devices/a0b7653f1c22/meta/capabilities"
        );
        assert_eq!(topics.metrics(), "fak/v1/devices/a0b7653f1c22/meta/metrics");
    }

    #[test]
    fn config_topic_layout() {
        let topics = fixture_topics();
        assert_eq!(
            topics.config_desired(),
            "fak/v1/devices/a0b7653f1c22/config/desired"
        );
        assert_eq!(
            topics.config_reported(),
            "fak/v1/devices/a0b7653f1c22/config/reported"
        );
    }

    #[test]
    fn parse_command_of_the_result_topic_is_none() {
        assert_eq!(
            fixture_topics().parse_command("fak/v1/devices/a0b7653f1c22/actionables/ping/result"),
            None
        );
    }

    #[test]
    fn parse_command_round_trip() {
        let topics = fixture_topics();
        assert_eq!(topics.parse_command(&topics.command("ping")), Some("ping"));
    }

    #[test]
    fn parse_command_of_another_device_is_none() {
        let topics = fixture_topics();
        let other = Topics::new(DeviceId::from_mac([0, 0, 0, 0, 0, 1]));
        assert_eq!(topics.parse_command(&other.command("ping")), None);
    }

    #[test]
    fn parse_command_of_a_readings_topic_is_none() {
        let topics = fixture_topics();
        assert_eq!(topics.parse_command(&topics.reading("moisture-01")), None);
    }

    #[test]
    fn valid_actionable_ids() {
        assert!(is_actionable_id("ping"));
        assert!(is_actionable_id("relay-on"));
    }

    #[test]
    fn actionable_ids_reject_an_invalid_one() {
        assert!(ActionableIds::new(&["ping", "a+b"]).is_none());
        assert!(ActionableIds::new(&[""]).is_none());
    }

    #[test]
    fn actionable_ids_keep_valid_ones() {
        let ids = ActionableIds::new(&["ping", "relay-on"]);
        assert_eq!(ids.map(ActionableIds::ids), Some(&["ping", "relay-on"][..]));
        assert_eq!(ActionableIds::NONE.ids(), [""; 0]);
    }

    #[test]
    fn invalid_actionable_ids() {
        for name in ["", "led/on", "a+b", "#"] {
            assert!(!is_actionable_id(name), "{name:?}");
        }
    }

    #[test]
    fn parse_command_empty_is_none() {
        let topics = fixture_topics();
        assert_eq!(topics.parse_command(&topics.command("")), None);
    }

    #[test]
    fn parse_command_with_extra_segment_is_none() {
        let topics = fixture_topics();
        assert_eq!(topics.parse_command(&topics.command("ping/extra")), None);
    }
}

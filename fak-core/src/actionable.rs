//! What a device can do when someone asks: its actionables, the commands they take and the answers they give.
//!
//! The only kind today is a switch, which is on or off.
//! A device lists its switches in an [`Actionables`], and the firmware builds `meta/capabilities` and the command topics from that list.
//! The contract is in the `fak-docs` repository, `docs/mqtt/organizacion-topicos.md`.
//!
//! ```
//! use fak_core::actionable::{Actionables, Switch, SwitchState, parse_command, result, state};
//!
//! // The `const` makes an ID that is not valid, or that is repeated, fail the build.
//! const ACTIONABLES: Actionables = match Actionables::new(&[Switch {
//!     id: "pump",
//!     safe_value: SwitchState::Off,
//! }]) {
//!     Some(actionables) => actionables,
//!     None => panic!("an actionable ID is not valid, or is repeated"),
//! };
//! assert_eq!(ACTIONABLES.switches()[0].id, "pump");
//!
//! let command = parse_command(br#"{ "value": "on" }"#);
//! assert_eq!(command, Ok(SwitchState::On));
//! assert_eq!(result(&command.map(|_| ())), r#"{"ok":true}"#);
//! assert_eq!(state(SwitchState::On, 1_700_000_000), r#"{ "value": "on", "ts": 1700000000 }"#);
//! ```

use std::collections::BTreeMap;

use serde_json::{json, value::RawValue};
use thiserror::Error;

use crate::topics::is_name_segment;

/// Whether a switch is on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchState {
    /// The switch is on.
    On,
    /// The switch is off.
    Off,
}

impl SwitchState {
    /// Every state, in the order `meta/capabilities` lists them.
    pub const ALL: [Self; 2] = [Self::On, Self::Off];

    /// The `value` that stands for this state in a payload.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

/// An actionable that is on or off, such as a pump or a light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switch {
    /// The `{actionable}` segment of its topics, for example `"pump"`.
    pub id: &'static str,
    /// The state the switch has after every boot, before any command.
    pub safe_value: SwitchState,
}

/// The actionables of a device, each with a valid ID of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Actionables(&'static [Switch]);

impl Actionables {
    /// No actionables: the device receives no commands.
    pub const NONE: Self = Self(&[]);

    /// The actionables in `switches`, or `None` if an ID is repeated or not valid (see [`is_name_segment`]).
    /// It is a `const fn`, so a wrong ID in a `const` fails the build instead of restarting the device.
    #[must_use]
    pub const fn new(switches: &'static [Switch]) -> Option<Self> {
        // A `const fn` can't use iterators, so each step takes the first switch off the list.
        let mut remaining = switches;
        while let [switch, later_switches @ ..] = remaining {
            if !is_name_segment(switch.id) || has_id(later_switches, switch.id) {
                return None;
            }
            remaining = later_switches;
        }
        Some(Self(switches))
    }

    /// The switches, in the order given to [`Actionables::new`].
    #[must_use]
    pub const fn switches(self) -> &'static [Switch] {
        self.0
    }
}

const fn has_id(switches: &[Switch], id: &str) -> bool {
    let mut remaining = switches;
    while let [switch, later_switches @ ..] = remaining {
        if crate::same_name(switch.id, id) {
            return true;
        }
        remaining = later_switches;
    }
    false
}

/// Why a command didn't run.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CommandError {
    /// The payload is not a JSON object with a `value`.
    #[error("the command must be a JSON object with a `value`")]
    InvalidPayload,
    /// The `value` is not one that the actionable takes.
    #[error("`value` must be \"on\" or \"off\"")]
    InvalidValue,
    /// A newer command for the same actionable arrived before this one ran.
    #[error("a newer command arrived before this one ran")]
    Superseded,
    /// The hardware refused. It holds the reason.
    #[error("the device couldn't do it: {0}")]
    Hardware(String),
}

impl CommandError {
    /// The `reason` field of the answer, for a program to compare.
    #[must_use]
    pub const fn reason(&self) -> &'static str {
        match self {
            Self::InvalidPayload => "invalid_payload",
            Self::InvalidValue => "invalid_value",
            Self::Superseded => "superseded",
            Self::Hardware(_) => "hardware_error",
        }
    }
}

/// Reads the state that the payload of a `command` asks for. Fields other than `value` are ignored.
///
/// # Errors
///
/// Returns [`CommandError::InvalidPayload`] or [`CommandError::InvalidValue`].
pub fn parse_command(payload: &[u8]) -> Result<SwitchState, CommandError> {
    // serde skips a `RawValue` without recursion, so a deeply nested payload can't overflow the small stack of the device.
    let document: BTreeMap<String, &RawValue> =
        serde_json::from_slice(payload).map_err(|_| CommandError::InvalidPayload)?;
    let value = document.get("value").ok_or(CommandError::InvalidPayload)?;
    let value: String =
        serde_json::from_str(value.get()).map_err(|_| CommandError::InvalidValue)?;
    SwitchState::ALL
        .into_iter()
        .find(|state| state.as_str() == value)
        .ok_or(CommandError::InvalidValue)
}

/// The payload of a `result`: how a command went.
#[must_use]
pub fn result(outcome: &Result<(), CommandError>) -> String {
    match outcome {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "reason": e.reason(), "detail": e.to_string() }),
    }
    .to_string()
}

/// The payload of a `state`.
/// `ts` is when the last command ran, or when the device put the switch in its safe value, in Unix seconds.
#[must_use]
pub fn state(state: SwitchState, ts: u64) -> String {
    format!(r#"{{ "value": "{}", "ts": {ts} }}"#, state.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE_PUMP: Switch = Switch {
        id: "pump",
        safe_value: SwitchState::Off,
    };
    const FIXTURE_LIGHT: Switch = Switch {
        id: "light",
        safe_value: SwitchState::On,
    };
    const FIXTURE_BAD_ID: Switch = Switch {
        id: "led/on",
        safe_value: SwitchState::Off,
    };

    #[test]
    fn actionables_keep_valid_switches() {
        let actionables = Actionables::new(&[FIXTURE_PUMP, FIXTURE_LIGHT]).unwrap();
        assert_eq!(actionables.switches(), [FIXTURE_PUMP, FIXTURE_LIGHT]);
        assert_eq!(Actionables::NONE.switches(), []);
    }

    #[test]
    fn actionables_reject_a_bad_or_repeated_id() {
        assert!(Actionables::new(&[FIXTURE_PUMP, FIXTURE_BAD_ID]).is_none());
        assert!(Actionables::new(&[FIXTURE_PUMP, FIXTURE_LIGHT, FIXTURE_PUMP]).is_none());
    }

    #[test]
    fn valid_commands() {
        for (payload, expected) in [
            (r#"{ "value": "on" }"#, SwitchState::On),
            (r#"{"value":"off"}"#, SwitchState::Off),
            (r#"{"value":"\u006fn","note":[1,{"a":2}]}"#, SwitchState::On),
        ] {
            assert_eq!(parse_command(payload.as_bytes()), Ok(expected), "{payload}");
        }
    }

    #[test]
    fn a_payload_that_is_not_an_object_with_a_value_is_refused() {
        for payload in ["", "on", "\"on\"", r#"["on"]"#, "{}", r#"{"value":"on""#] {
            assert_eq!(
                parse_command(payload.as_bytes()),
                Err(CommandError::InvalidPayload),
                "{payload}"
            );
        }
        assert_eq!(
            parse_command(b"{\"value\":\"\xff\"}"),
            Err(CommandError::InvalidPayload)
        );
    }

    #[test]
    fn an_unknown_value_is_refused() {
        for payload in [
            r#"{"value":"ON"}"#,
            r#"{"value":true}"#,
            r#"{"value":null}"#,
            r#"{"value":""}"#,
            r#"{"value":{"value":"on"}}"#,
        ] {
            assert_eq!(
                parse_command(payload.as_bytes()),
                Err(CommandError::InvalidValue),
                "{payload}"
            );
        }
    }

    #[test]
    fn a_deeply_nested_command_does_not_overflow_the_stack() {
        let nested = format!(
            r#"{{"note":{}{},"value":"on"}}"#,
            "[".repeat(50_000),
            "]".repeat(50_000)
        );
        assert_eq!(parse_command(nested.as_bytes()), Ok(SwitchState::On));
    }

    #[test]
    fn result_payloads() {
        assert_eq!(result(&Ok(())), r#"{"ok":true}"#);
        let refused: serde_json::Value =
            serde_json::from_str(&result(&Err(CommandError::InvalidValue))).unwrap();
        assert_eq!(
            refused,
            json!({ "ok": false, "reason": "invalid_value", "detail": "`value` must be \"on\" or \"off\"" })
        );
    }

    #[test]
    fn every_error_has_its_own_reason() {
        let errors = [
            CommandError::InvalidPayload,
            CommandError::InvalidValue,
            CommandError::Superseded,
            CommandError::Hardware(String::new()),
        ];
        // A new variant fails to compile here, as a reminder to add it to the list.
        for error in &errors {
            match error {
                CommandError::InvalidPayload
                | CommandError::InvalidValue
                | CommandError::Superseded
                | CommandError::Hardware(_) => {}
            }
        }
        let reasons = errors.map(|error| error.reason());
        assert_eq!(
            reasons,
            [
                "invalid_payload",
                "invalid_value",
                "superseded",
                "hardware_error"
            ]
        );
    }

    #[test]
    fn state_payload() {
        assert_eq!(
            state(SwitchState::Off, 1_082_728_800),
            r#"{ "value": "off", "ts": 1082728800 }"#
        );
    }
}

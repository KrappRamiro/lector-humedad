//! The JSON bodies the device publishes over MQTT.
//!
//! [`online`] goes to the availability topic after the device connects, and the broker publishes [`OFFLINE`] there if the device drops.
//! [`reading`] goes to a gauge's `readings/<name>` topic.
//! Every `ts` is Unix seconds.
//!
//! ```
//! use fak_core::gauge::{Reading, Value};
//! use fak_core::payload;
//!
//! assert_eq!(
//!     payload::online(1_700_000_000),
//!     r#"{ "state": "online", "ts": 1700000000 }"#
//! );
//! assert_eq!(payload::OFFLINE, r#"{ "state": "offline" }"#);
//!
//! let reading = Reading { value: Value::Integer(42), ts: 1_700_000_000 };
//! assert_eq!(
//!     payload::reading(&reading),
//!     r#"{ "value": 42, "ts": 1700000000 }"#
//! );
//! ```

use crate::gauge::{Reading, Value};

/// Last Will payload, published by the broker when the device disconnects abruptly without saying goodbye.
/// Could we say the device was a bad boy? (i should be revoken internet access)
pub const OFFLINE: &str = r#"{ "state": "offline" }"#;

/// Availability payload the device publishes after connecting.
/// `ts` is a timestamp in Unix seconds
#[must_use]
pub fn online(ts: u64) -> String {
    // Here `{ts}` is replaced by the value of the variable `ts`.
    // Writing `{{  }}` escapes the braces, so the output has a literal `{ }`.
    format!(r#"{{ "state": "online", "ts": {ts} }}"#)
}

/// Reading payload for a gauge's `readings/<name>` topic.
#[must_use]
pub fn reading(reading: &Reading) -> String {
    let value = match reading.value {
        Value::Integer(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        // Do not add a `_ =>` arm.
        // If you add one, the day you add another data type to `Value` the compiler will not warn you.
        // You will pay for it then.
    };
    format!(r#"{{ "value": {value}, "ts": {} }}"#, reading.ts)
}

#[cfg(test)]
mod tests {
    use super::*;

    //  Mi cumple :)    TZ=America/Argentina/Buenos_Aires date -d '2004-04-23 11:00:00' +%s
    const FIXTURE_TS: u64 = 1_082_728_800;

    #[test]
    fn online_payload() {
        assert_eq!(
            online(FIXTURE_TS),
            r#"{ "state": "online", "ts": 1082728800 }"#
        );
    }

    #[test]
    fn offline_payload() {
        assert_eq!(OFFLINE, r#"{ "state": "offline" }"#);
    }

    #[test]
    fn integer_reading_payload() {
        let r = Reading {
            value: Value::Integer(42),
            ts: FIXTURE_TS,
        };
        assert_eq!(reading(&r), r#"{ "value": 42, "ts": 1082728800 }"#);
    }

    #[test]
    fn negative_integer_reading_payload() {
        let r = Reading {
            value: Value::Integer(-5),
            ts: FIXTURE_TS,
        };
        assert_eq!(reading(&r), r#"{ "value": -5, "ts": 1082728800 }"#);
    }

    #[test]
    fn bool_reading_payload() {
        let r = Reading {
            value: Value::Bool(true),
            ts: FIXTURE_TS,
        };
        assert_eq!(reading(&r), r#"{ "value": true, "ts": 1082728800 }"#);
    }
}

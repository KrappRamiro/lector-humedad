//! What a sensor measures and how the rest of the code reads it.

use std::cell::Cell;

/// The value of one measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    /// A whole number, such as a moisture percentage.
    Integer(i32),
    /// An on or off state.
    Bool(bool),
}

impl From<u8> for Value {
    fn from(v: u8) -> Self {
        Value::Integer(i32::from(v))
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}

/// What will be published into `readings/<name>`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    /// What the sensor measured.
    pub value: Value,
    /// Unix seconds, taken when the hardware sensor was read
    pub ts: u64,
}

/// Tracks some hardware sensor. Provides read access to the latest value of the sensor via the `latest` function
pub trait Gauge {
    /// Short name of what this gauge measures, for example `"moisture-01"`.
    /// Used as the last segment of the `readings/<name>` topic.
    fn name(&self) -> &'static str;
    /// `None` until the first reading, or after a failed one
    fn latest(&self) -> Option<Reading>;
}

/// A gauge that holds the latest reading of one sensor.
///
/// A sensor task stores each reading with [`LatestGauge::store`], and the display and publish tasks read it through [`Gauge`].
/// What the sensor measures before converting (for example millivolts) stays inside the sensor and is never stored here.
/// A new quantity, such as a temperature, is a new [`Value`] variant, not a new gauge type.
///
/// It is not `Sync`: the tasks that share it run inside one `block_on`, on one thread.
#[derive(Debug)]
pub struct LatestGauge {
    name: &'static str,
    latest: Cell<Option<Reading>>,
}

impl LatestGauge {
    /// Creates a gauge with no reading yet.
    /// `name` is the last segment of the `readings/<name>` topic, for example `"moisture-01"`.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            latest: Cell::new(None),
        }
    }

    /// Stores the latest reading, or `None` after a failed read.
    pub fn store(&self, reading: Option<Reading>) {
        self.latest.set(reading);
    }
}

impl Gauge for LatestGauge {
    fn name(&self) -> &'static str {
        self.name
    }

    fn latest(&self) -> Option<Reading> {
        self.latest.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE_READING: Reading = Reading {
        value: Value::Integer(42),
        ts: 1_700_000_000,
    };

    #[test]
    fn new_gauge_has_no_reading() {
        assert_eq!(LatestGauge::new("moisture-01").latest(), None);
    }

    #[test]
    fn stored_reading_is_the_latest() {
        let gauge = LatestGauge::new("moisture-01");
        gauge.store(Some(FIXTURE_READING));
        assert_eq!(gauge.latest(), Some(FIXTURE_READING));
    }

    #[test]
    fn failed_read_clears_the_reading() {
        let gauge = LatestGauge::new("moisture-01");
        gauge.store(Some(FIXTURE_READING));
        gauge.store(None);
        assert_eq!(gauge.latest(), None);
    }

    #[test]
    fn name_is_the_given_name() {
        assert_eq!(LatestGauge::new("moisture-01").name(), "moisture-01");
    }

    #[test]
    fn u8_becomes_integer() {
        assert_eq!(Value::from(42_u8), Value::Integer(42));
    }

    #[test]
    fn largest_u8_becomes_integer() {
        assert_eq!(Value::from(255_u8), Value::Integer(255));
    }

    #[test]
    fn bool_becomes_bool() {
        assert_eq!(Value::from(true), Value::Bool(true));
    }
}

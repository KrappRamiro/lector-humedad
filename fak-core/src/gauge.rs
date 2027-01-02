//! What a sensor measures and how the rest of the code reads it.
//!
//! A sensor task owns a [`LatestGauge`] and stores each reading in it.
//! The display task and the publish task read it through the [`Gauge`] trait, so they don't know which sensor it is.
//! A failed read stores `None`, which readers see as "no reading".
//!
//! ```
//! use fak_core::gauge::{Gauge, GaugeSpec, LatestGauge, Reading, Value};
//!
//! // The `const` makes a wrong name fail the build.
//! let gauge = LatestGauge::new(const { GaugeSpec::new("moisture-01", "%").with_range(0, 100) });
//! assert_eq!(gauge.latest(), None);
//!
//! // The sensor task stores a reading.
//! let reading = Reading { value: Value::from(42_u8), ts: 1_700_000_000 };
//! gauge.store(Some(reading));
//!
//! // The display and publish tasks read it.
//! assert_eq!(gauge.name(), "moisture-01");
//! assert_eq!(gauge.latest(), Some(reading));
//!
//! // A failed read clears it.
//! gauge.store(None);
//! assert_eq!(gauge.latest(), None);
//! ```

use std::{cell::Cell, collections::BTreeSet};

use crate::topics::is_name_segment;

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

impl From<u16> for Value {
    fn from(v: u16) -> Self {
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

/// What a gauge measures: its name, its unit and its range.
/// `meta/capabilities` describes each reading with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GaugeSpec {
    name: &'static str,
    unit: Option<&'static str>,
    range: Option<(i32, i32)>,
}

impl GaugeSpec {
    /// A gauge called `name`, such as `"moisture-01"`, that measures in `unit`, such as `"%"`.
    /// Call it in a `const`, so a wrong name fails the build.
    ///
    /// # Panics
    ///
    /// If `name` can't be a segment of a topic (see [`is_name_segment`]).
    #[must_use]
    pub const fn new(name: &'static str, unit: &'static str) -> Self {
        Self {
            unit: Some(unit),
            ..Self::without_unit(name)
        }
    }

    /// A gauge whose value has no unit, such as an open door.
    /// Call it in a `const`, so a wrong name fails the build.
    ///
    /// # Panics
    ///
    /// If `name` can't be a segment of a topic (see [`is_name_segment`]).
    #[must_use]
    pub const fn without_unit(name: &'static str) -> Self {
        assert!(
            is_name_segment(name),
            "the name of a gauge can't be empty or have `/`, `+` or `#`"
        );
        Self {
            name,
            unit: None,
            range: None,
        }
    }

    /// The same gauge, whose values go from `min` to `max`, both included.
    ///
    /// # Panics
    ///
    /// If `min` is above `max`.
    #[must_use]
    pub const fn with_range(self, min: i32, max: i32) -> Self {
        assert!(
            min <= max,
            "the range of a gauge goes from its smallest value to its largest"
        );
        Self {
            range: Some((min, max)),
            ..self
        }
    }

    /// The last segment of the `readings/<name>` topic.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The unit of the value, if it has one.
    #[must_use]
    pub const fn unit(&self) -> Option<&'static str> {
        self.unit
    }

    /// The smallest and the largest value, if they are known.
    #[must_use]
    pub const fn range(&self) -> Option<(i32, i32)> {
        self.range
    }
}

/// Tracks some hardware sensor. Provides read access to the latest value of the sensor via the `latest` function
pub trait Gauge {
    /// What this gauge measures.
    fn spec(&self) -> GaugeSpec;
    /// Short name of what this gauge measures, for example `"moisture-01"`.
    /// Used as the last segment of the `readings/<name>` topic.
    fn name(&self) -> &'static str {
        self.spec().name()
    }
    /// `None` until the first reading, or after a failed one
    fn latest(&self) -> Option<Reading>;
}

/// The first name that two of the gauges share, if any.
#[must_use]
pub fn repeated_name(gauges: &[&dyn Gauge]) -> Option<&'static str> {
    let mut seen = BTreeSet::new();
    gauges
        .iter()
        .map(|gauge| gauge.name())
        .find(|name| !seen.insert(*name))
}

/// A gauge that holds the latest reading of one sensor.
///
/// A sensor task stores each reading with [`LatestGauge::store`], and the display and publish tasks read it through [`Gauge`].
/// One gauge holds one quantity. What the sensor measures before converting, such as millivolts, goes in a gauge of its own.
/// A new quantity, such as a temperature, is a new [`Value`] variant, not a new gauge type.
///
/// It is not `Sync`: the tasks that share it run inside one `block_on`, on one thread.
#[derive(Debug)]
pub struct LatestGauge {
    spec: GaugeSpec,
    latest: Cell<Option<Reading>>,
}

impl LatestGauge {
    /// Creates a gauge with no reading yet.
    #[must_use]
    pub const fn new(spec: GaugeSpec) -> Self {
        Self {
            spec,
            latest: Cell::new(None),
        }
    }

    /// Stores the latest reading, or `None` after a failed read.
    pub fn store(&self, reading: Option<Reading>) {
        self.latest.set(reading);
    }
}

impl Gauge for LatestGauge {
    fn spec(&self) -> GaugeSpec {
        self.spec
    }

    fn latest(&self) -> Option<Reading> {
        self.latest.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE_SPEC: GaugeSpec = GaugeSpec::new("moisture-01", "%").with_range(0, 100);

    const FIXTURE_READING: Reading = Reading {
        value: Value::Integer(42),
        ts: 1_700_000_000,
    };

    #[test]
    fn new_gauge_has_no_reading() {
        assert_eq!(LatestGauge::new(FIXTURE_SPEC).latest(), None);
    }

    #[test]
    fn stored_reading_is_the_latest() {
        let gauge = LatestGauge::new(FIXTURE_SPEC);
        gauge.store(Some(FIXTURE_READING));
        assert_eq!(gauge.latest(), Some(FIXTURE_READING));
    }

    #[test]
    fn failed_read_clears_the_reading() {
        let gauge = LatestGauge::new(FIXTURE_SPEC);
        gauge.store(Some(FIXTURE_READING));
        gauge.store(None);
        assert_eq!(gauge.latest(), None);
    }

    #[test]
    fn name_is_the_given_name() {
        assert_eq!(LatestGauge::new(FIXTURE_SPEC).name(), "moisture-01");
    }

    #[test]
    fn spec_keeps_the_unit_and_the_range() {
        let spec = LatestGauge::new(FIXTURE_SPEC).spec();
        assert_eq!((spec.unit(), spec.range()), (Some("%"), Some((0, 100))));
        let door = GaugeSpec::without_unit("door");
        assert_eq!((door.unit(), door.range()), (None, None));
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

    #[test]
    fn a_repeated_name_is_found() {
        let percent = LatestGauge::new(FIXTURE_SPEC);
        let millivolts = LatestGauge::new(GaugeSpec::new("moisture-01-mv", "mV"));
        let copy = LatestGauge::new(GaugeSpec::new("moisture-01", "mV"));
        assert_eq!(repeated_name(&[&percent, &millivolts]), None);
        assert_eq!(
            repeated_name(&[&percent, &millivolts, &copy]),
            Some("moisture-01")
        );
    }

    #[test]
    #[should_panic(expected = "the name of a gauge")]
    fn a_name_with_a_topic_level_panics() {
        assert_eq!(GaugeSpec::new("moisture/01", "%").name(), "moisture/01");
    }

    #[test]
    #[should_panic(expected = "the range of a gauge")]
    fn a_range_backwards_panics() {
        assert_eq!(FIXTURE_SPEC.with_range(100, 0).range(), None);
    }
}

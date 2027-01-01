//! The runtime configuration of a device: what `config/desired` asks for and what `config/reported` answers.
//!
//! A [`CalibrationSlot`] holds the calibration of one sensor while the device runs.
//! [`evaluate`] reads a `config/desired` document and says what to change and what to refuse.
//! [`report`] builds the `config/reported` document.
//! This module decides, and the firmware saves and publishes.
//!
//! Each part of a document is accepted or refused alone, so a valid calibration beside an unknown setting still counts.
//! If a reading or a setting is repeated, the last one counts. A repeated field inside a calibration refuses that calibration.
//! The contract is in the `fak-docs` repository, `docs/mqtt/organizacion-topicos.md`.
//!
//! ```
//! use fak_core::{
//!     device_config::{CalibrationSlot, CalibrationSlots, evaluate, report},
//!     moisture::Calibration,
//! };
//!
//! const DEFAULT: Calibration = match Calibration::new(2536, 879) {
//!     Ok(calibration) => calibration,
//!     Err(_) => panic!("the default calibration is not valid"),
//! };
//! // The `const` block makes a wrong name fail the build.
//! let slots = const { CalibrationSlots::new([CalibrationSlot::new("moisture-01", DEFAULT)]) };
//!
//! let desired = br#"{"readings":{"moisture-01":{"calibration":{"dry_mv":2500,"wet_mv":900}}}}"#;
//! let evaluation = evaluate(desired, &slots)?;
//! for change in evaluation.changes {
//!     // The firmware saves the value here, before using it.
//!     change.slot.set_saved(change.calibration);
//! }
//! let [slot] = slots.each();
//! assert_eq!(slot.calibration(), Calibration::new(2500, 900)?);
//! assert_eq!(
//!     report(&slots, &Ok(evaluation.rejected), 1_700_000_000),
//!     r#"{"applied":{"readings":{"moisture-01":{"calibration":{"dry_mv":2500,"wet_mv":900}}}},"defaults":[],"rejected":{},"ts":1700000000}"#
//! );
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::{cell::Cell, collections::BTreeMap};

use serde::Deserialize;
use serde_json::{Map, Value, json, value::RawValue};
use thiserror::Error;

use crate::moisture::Calibration;

/// The longest key that NVS, the flash storage of the device, accepts.
const MAX_KEY_LEN: usize = 15;

/// The most unknown parts that one report lists.
/// The refusals about the device's own sensors are always listed, because the number of sensors limits them.
/// A document can hold over a hundred unknown names, and the report goes out every minute.
const MAX_REJECTED: usize = 8;

/// The calibration one sensor uses now, and whether it was saved on the device.
///
/// It is not `Sync`: the tasks that share it run on one thread.
#[derive(Debug)]
pub struct CalibrationSlot {
    name: &'static str,
    calibration: Cell<Calibration>,
    saved: Cell<bool>,
}

impl CalibrationSlot {
    /// Creates the slot of the gauge `name`, with the calibration built into the firmware.
    /// Call it in a `const` block, so a name that is too long fails the build.
    ///
    /// # Panics
    ///
    /// Panics if `name` is empty or longer than 15 bytes, the limit of the key it is saved under.
    #[must_use]
    pub const fn new(name: &'static str, default: Calibration) -> Self {
        assert!(
            !name.is_empty() && name.len() <= MAX_KEY_LEN,
            "a calibrated gauge needs a name of 1 to 15 bytes"
        );
        Self {
            name,
            calibration: Cell::new(default),
            saved: Cell::new(false),
        }
    }

    const fn shares_name_with_any(&self, others: &[Self]) -> bool {
        let mut remaining = others;
        while let [other, later_slots @ ..] = remaining {
            if same_name(self.name, other.name) {
                return true;
            }
            remaining = later_slots;
        }
        false
    }

    /// The name of the gauge, which is also the key it is saved under.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The calibration in use.
    #[must_use]
    pub fn calibration(&self) -> Calibration {
        self.calibration.get()
    }

    /// Starts using `calibration`, which the device has saved.
    pub fn set_saved(&self, calibration: Calibration) {
        self.calibration.set(calibration);
        self.saved.set(true);
    }
}

/// The slots of all the calibrated sensors of a device, each with its own name.
///
/// Two slots with one name would share a saved value, and only the first would take a new one.
/// So everything that works on a device's slots takes this type, and it can't hold a repeated name.
///
/// ```
/// use fak_core::{device_config::{CalibrationSlot, CalibrationSlots}, moisture::Calibration};
///
/// const DEFAULT: Calibration = match Calibration::new(2536, 879) {
///     Ok(calibration) => calibration,
///     Err(_) => panic!("the default calibration is not valid"),
/// };
/// let slots = const {
///     CalibrationSlots::new([
///         CalibrationSlot::new("moisture-01", DEFAULT),
///         CalibrationSlot::new("moisture-02", DEFAULT),
///     ])
/// };
/// // Each sensor borrows its own slot.
/// let [first, second] = slots.each();
/// assert_eq!(second.name(), "moisture-02");
/// # assert_eq!(first.name(), "moisture-01");
/// ```
#[derive(Debug)]
pub struct CalibrationSlots<const N: usize>([CalibrationSlot; N]);

impl<const N: usize> CalibrationSlots<N> {
    /// Groups the slots of a device.
    /// Call it in a `const` block, so a repeated name fails the build.
    ///
    /// # Panics
    ///
    /// Panics if two slots have the same name.
    #[must_use]
    pub const fn new(slots: [CalibrationSlot; N]) -> Self {
        // A `const fn` can't use iterators, so each step takes the first slot off the list.
        let mut remaining: &[CalibrationSlot] = &slots;
        while let [slot, later_slots @ ..] = remaining {
            assert!(
                !slot.shares_name_with_any(later_slots),
                "two calibrated gauges have the same name"
            );
            remaining = later_slots;
        }
        Self(slots)
    }

    /// The slots, in the order given to [`CalibrationSlots::new`].
    #[must_use]
    pub const fn each(&self) -> &[CalibrationSlot; N] {
        &self.0
    }
}

/// Whether two names are equal. `==` on strings doesn't work in a `const fn`.
const fn same_name(left: &str, right: &str) -> bool {
    let (mut left, mut right) = (left.as_bytes(), right.as_bytes());
    while let ([left_byte, left_rest @ ..], [right_byte, right_rest @ ..]) = (left, right) {
        if *left_byte != *right_byte {
            return false;
        }
        left = left_rest;
        right = right_rest;
    }
    left.is_empty() && right.is_empty()
}

/// Why a whole `config/desired` document was refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DocumentError {
    /// The payload is not a JSON object.
    #[error("the document must be a JSON object: {0}")]
    NotAnObject(String),
    /// The message didn't fit in the receive buffer of the device.
    #[error("the document is too big: {bytes} bytes")]
    TooBig {
        /// The size of the message.
        bytes: usize,
    },
}

/// The parts of a document that the device refused, each with its reason.
/// It has the same shape as the document, with a reason in place of each refused part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rejected {
    parts: Map<String, Value>,
    /// How many unknown parts `parts` holds.
    listed: usize,
    /// How many unknown parts were left out.
    unlisted: usize,
}

impl Rejected {
    /// Refuses the calibration of the gauge `name`, which the device has.
    pub fn refuse_calibration(&mut self, name: &str, reason: &str) {
        self.insert(&["readings", name, "calibration"], reason);
    }

    /// Refuses a part the device doesn't know, or only counts it when the list is full.
    fn refuse_unknown(&mut self, path: &[&str], reason: &str) {
        if self.listed == MAX_REJECTED {
            self.unlisted += 1;
        } else {
            self.listed += 1;
            self.insert(path, reason);
        }
    }

    /// Puts `reason` at `path`, and creates the objects on the way.
    fn insert(&mut self, path: &[&str], reason: &str) {
        let Some((last, parents)) = path.split_last() else {
            return;
        };
        let mut object = &mut self.parts;
        for parent in parents {
            let child = object
                .entry(*parent)
                .or_insert_with(|| Value::Object(Map::new()));
            // A reason already refuses the whole parent.
            let Value::Object(child) = child else {
                return;
            };
            object = child;
        }
        object.insert((*last).to_owned(), reason.into());
    }
}

/// A calibration to save and then use.
#[derive(Debug)]
pub struct Change<'a> {
    /// The sensor it belongs to.
    pub slot: &'a CalibrationSlot,
    /// The new value.
    pub calibration: Calibration,
}

/// What a `config/desired` document asks for, already checked.
#[derive(Debug, Default)]
pub struct Evaluation<'a> {
    /// The calibrations to save. One that is already saved is not here.
    pub changes: Vec<Change<'a>>,
    /// The parts that were refused.
    pub rejected: Rejected,
}

/// A JSON object whose values are not parsed yet.
/// serde skips them without recursion, so a deeply nested value can't overflow the small stack of the device.
type Object<'a> = BTreeMap<String, &'a RawValue>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DesiredCalibration {
    dry_mv: u16,
    wet_mv: u16,
}

/// Checks a `config/desired` document against the sensors of the device. It changes nothing.
///
/// # Errors
///
/// Returns [`DocumentError::NotAnObject`] if the payload is not a JSON object.
/// Any smaller problem goes to [`Evaluation::rejected`].
pub fn evaluate<'a, const N: usize>(
    payload: &[u8],
    slots: &'a CalibrationSlots<N>,
) -> Result<Evaluation<'a>, DocumentError> {
    let document: Object =
        serde_json::from_slice(payload).map_err(|e| DocumentError::NotAnObject(e.to_string()))?;
    let mut evaluation = Evaluation::default();
    for (key, value) in document {
        if key != "readings" {
            evaluation
                .rejected
                .refuse_unknown(&[&key], "this device has no such setting");
            continue;
        }
        match serde_json::from_str::<Object>(value.get()) {
            Ok(readings) => {
                for (name, settings) in readings {
                    evaluate_reading(&name, settings, slots.each(), &mut evaluation);
                }
            }
            Err(_) => evaluation
                .rejected
                .insert(&["readings"], "must be an object"),
        }
    }
    Ok(evaluation)
}

fn evaluate_reading<'a>(
    name: &str,
    settings: &RawValue,
    slots: &'a [CalibrationSlot],
    evaluation: &mut Evaluation<'a>,
) {
    let rejected = &mut evaluation.rejected;
    let Some(slot) = slots.iter().find(|slot| slot.name == name) else {
        rejected.refuse_unknown(
            &["readings", name],
            "this device has no such reading, or it takes no settings",
        );
        return;
    };
    let Ok(settings) = serde_json::from_str::<Object>(settings.get()) else {
        rejected.insert(&["readings", name], "must be an object");
        return;
    };
    for (setting, value) in settings {
        if setting != "calibration" {
            rejected.refuse_unknown(
                &["readings", name, &setting],
                "this device has no such setting",
            );
            continue;
        }
        match parse_calibration(value) {
            Ok(calibration) if slot.saved.get() && slot.calibration() == calibration => {}
            Ok(calibration) => evaluation.changes.push(Change { slot, calibration }),
            Err(reason) => rejected.refuse_calibration(name, &reason),
        }
    }
}

fn parse_calibration(value: &RawValue) -> Result<Calibration, String> {
    // serde also builds a struct from an array, and `[780, 2309]` doesn't say which one is the dry reading.
    if !value.get().starts_with('{') {
        return Err("must be an object with `dry_mv` and `wet_mv`".to_owned());
    }
    let DesiredCalibration { dry_mv, wet_mv } =
        serde_json::from_str(value.get()).map_err(|e| without_position(&e))?;
    Calibration::new(dry_mv, wet_mv).map_err(|e| e.to_string())
}

/// The text of `error` without its line and column.
/// They count from the start of the calibration, not of the document the user sent.
fn without_position(error: &serde_json::Error) -> String {
    let text = error.to_string();
    let position = format!(" at line {} column {}", error.line(), error.column());
    text.strip_suffix(&position).unwrap_or(&text).to_owned()
}

/// Builds the `config/reported` document: what the device uses now, and how the last `config/desired` went.
/// `ts` is the time of the report, in Unix seconds.
#[must_use]
pub fn report<const N: usize>(
    slots: &CalibrationSlots<N>,
    outcome: &Result<Rejected, DocumentError>,
    ts: u64,
) -> String {
    let readings: Map<String, Value> = slots
        .each()
        .iter()
        .map(|slot| {
            let calibration = slot.calibration();
            let settings = json!({
                "calibration": { "dry_mv": calibration.dry_mv(), "wet_mv": calibration.wet_mv() }
            });
            (slot.name.to_owned(), settings)
        })
        .collect();
    let defaults: Vec<&str> = slots
        .each()
        .iter()
        .filter(|slot| !slot.saved.get())
        .map(|slot| slot.name)
        .collect();
    let mut document = json!({
        "applied": { "readings": readings },
        "defaults": defaults,
        "rejected": {},
        "ts": ts,
    });
    match outcome {
        Ok(rejected) => {
            document["rejected"] = Value::Object(rejected.parts.clone());
            // Beside `rejected`, because inside it a setting could have this same name.
            if rejected.unlisted > 0 {
                document["unlisted"] = rejected.unlisted.into();
            }
        }
        Err(e) => document["error"] = e.to_string().into(),
    }
    document.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE_TS: u64 = 1_082_728_800;
    const FIXTURE_DEFAULT: Calibration = match Calibration::new(2309, 780) {
        Ok(calibration) => calibration,
        Err(_) => panic!("fixture calibration"),
    };

    fn slot(name: &'static str) -> CalibrationSlot {
        CalibrationSlot::new(name, FIXTURE_DEFAULT)
    }

    fn slots<const N: usize>(names: [&'static str; N]) -> CalibrationSlots<N> {
        CalibrationSlots::new(names.map(slot))
    }

    /// Evaluates `payload` for a device with `moisture-01` and returns the values to change and the refused parts.
    fn run(payload: &str) -> (Vec<Calibration>, Value) {
        let slots = slots(["moisture-01"]);
        let evaluation = evaluate(payload.as_bytes(), &slots).unwrap();
        (
            evaluation.changes.iter().map(|c| c.calibration).collect(),
            Value::Object(evaluation.rejected.parts),
        )
    }

    #[test]
    fn valid_calibration_is_a_change() {
        let (changes, rejected) =
            run(r#"{"readings":{"moisture-01":{"calibration":{"dry_mv":2500,"wet_mv":900}}}}"#);
        assert_eq!(changes, [Calibration::new(2500, 900).unwrap()]);
        assert_eq!(rejected, json!({}));
    }

    #[test]
    fn a_value_equal_to_the_default_is_still_saved() {
        let slots = slots(["moisture-01"]);
        let payload =
            br#"{"readings":{"moisture-01":{"calibration":{"dry_mv":2309,"wet_mv":780}}}}"#;
        assert_eq!(evaluate(payload, &slots).unwrap().changes.len(), 1);

        slots.each()[0].set_saved(FIXTURE_DEFAULT);
        assert!(evaluate(payload, &slots).unwrap().changes.is_empty());
    }

    #[test]
    fn evaluate_changes_nothing() {
        let slots = slots(["moisture-01"]);
        let payload =
            br#"{"readings":{"moisture-01":{"calibration":{"dry_mv":2500,"wet_mv":900}}}}"#;
        let _evaluation = evaluate(payload, &slots).unwrap();
        assert_eq!(slots.each()[0].calibration(), FIXTURE_DEFAULT);
    }

    #[test]
    fn each_sensor_gets_its_own_calibration() {
        let slots = slots(["moisture-01", "moisture-02"]);
        let payload = br#"{"readings":{
            "moisture-02":{"calibration":{"dry_mv":2500,"wet_mv":900}},
            "moisture-01":{"calibration":{"dry_mv":2400,"wet_mv":800}}}}"#;
        let changes = evaluate(payload, &slots).unwrap().changes;
        let found: Vec<_> = changes
            .iter()
            .map(|c| (c.slot.name(), c.calibration.dry_mv()))
            .collect();
        assert_eq!(found, [("moisture-01", 2400), ("moisture-02", 2500)]);
    }

    #[test]
    fn unknown_parts_are_refused_alone() {
        let (changes, rejected) = run(r#"{
            "actionables":{"pump":{"max_run_s":600}},
            "readings":{
                "moisture-01":{"calibration":{"dry_mv":2500,"wet_mv":900},"interval_s":60},
                "moisture-09":{"calibration":{"dry_mv":2500,"wet_mv":900}}}}"#);
        assert_eq!(changes.len(), 1);
        assert_eq!(
            rejected,
            json!({
                "actionables": "this device has no such setting",
                "readings": {
                    "moisture-01": { "interval_s": "this device has no such setting" },
                    "moisture-09": "this device has no such reading, or it takes no settings",
                }
            })
        );
    }

    #[test]
    fn bad_calibrations_are_refused_with_a_reason() {
        for (value, reason) in [
            (r#"{"dry_mv":780,"wet_mv":2309}"#, "must be above wet"),
            (r#"{"dry_mv":23090,"wet_mv":780}"#, "3000"),
            (r#"{"dry_mv":70000,"wet_mv":780}"#, "u16"),
            (r#"{"dry_mv":-1,"wet_mv":780}"#, "u16"),
            (r#"{"dry_mv":"2309","wet_mv":780}"#, "u16"),
            (r#"{"dry_mv":2309.5,"wet_mv":780}"#, "u16"),
            (r#"{"dry_mv":2309}"#, "wet_mv"),
            (r#"{"dry_mv":2309,"wet_mv":780,"x":1}"#, "unknown field"),
            ("[2309,780]", "must be an object"),
            ("null", "must be an object"),
        ] {
            let (changes, rejected) = run(&format!(
                r#"{{"readings":{{"moisture-01":{{"calibration":{value}}}}}}}"#
            ));
            assert!(changes.is_empty(), "{value}");
            let found = rejected["readings"]["moisture-01"]["calibration"]
                .as_str()
                .unwrap();
            assert!(found.contains(reason), "{value}: {found}");
        }
    }

    #[test]
    fn a_part_that_must_be_an_object_is_refused() {
        assert_eq!(
            run(r#"{"readings":null}"#).1,
            json!({ "readings": "must be an object" })
        );
        assert_eq!(
            run(r#"{"readings":{"moisture-01":7}}"#).1,
            json!({ "readings": { "moisture-01": "must be an object" } })
        );
    }

    #[test]
    fn a_document_that_is_not_an_object_is_refused_whole() {
        for payload in [&b"{"[..], b"", b"[]", b"7", b"{} x", b"\xff\xfe"] {
            assert!(
                matches!(
                    evaluate(payload, &slots([])),
                    Err(DocumentError::NotAnObject(_))
                ),
                "{payload:?}"
            );
        }
    }

    #[test]
    fn deep_nesting_is_refused_without_overflow() {
        let deep = "[".repeat(100_000) + &"]".repeat(100_000);
        // With recursion, this depth overflows a stack of any reasonable size, so a small one proves that there is none.
        std::thread::Builder::new()
            .stack_size(16 * 1024)
            .spawn(move || {
                for payload in [
                    format!(r#"{{"x":{deep}}}"#),
                    format!(r#"{{"readings":{deep}}}"#),
                    format!(r#"{{"readings":{{"moisture-01":{deep}}}}}"#),
                    format!(r#"{{"readings":{{"moisture-01":{{"calibration":{deep}}}}}}}"#),
                    format!(
                        r#"{{"readings":{{"moisture-01":{{"calibration":{{"dry_mv":{deep}}}}}}}}}"#
                    ),
                ] {
                    assert_eq!(run(&payload).0, []);
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn a_long_list_of_refused_parts_is_cut() {
        let parts: Vec<String> = (0..20).map(|n| format!(r#""s{n}":1"#)).collect();
        let document = format!("{{{}}}", parts.join(","));
        let rejected = evaluate(document.as_bytes(), &slots([])).unwrap().rejected;
        let report: Value =
            serde_json::from_str(&report(&slots([]), &Ok(rejected), FIXTURE_TS)).unwrap();
        assert_eq!(report["unlisted"], 12);
        assert_eq!(report["rejected"].as_object().unwrap().len(), MAX_REJECTED);
    }

    #[test]
    fn a_full_list_never_hides_a_refused_calibration() {
        let parts: Vec<String> = (0..20).map(|n| format!(r#""a{n}":1"#)).collect();
        let (_, rejected) = run(&format!(
            r#"{{{},"readings":{{"moisture-01":{{"calibration":{{"dry_mv":1,"wet_mv":2}}}}}}}}"#,
            parts.join(",")
        ));
        assert!(rejected["readings"]["moisture-01"]["calibration"].is_string());
    }

    #[test]
    fn a_refused_calibration_gives_no_position() {
        let (_, rejected) =
            run(r#"{"readings":{"moisture-01":{"calibration":{"dry_mv":70000,"wet_mv":780}}}}"#);
        let reason = rejected["readings"]["moisture-01"]["calibration"]
            .as_str()
            .unwrap();
        assert!(reason.ends_with("expected u16"), "{reason}");
    }

    #[test]
    fn a_repeated_field_refuses_the_calibration() {
        let (changes, rejected) = run(
            r#"{"readings":{"moisture-01":{"calibration":{"dry_mv":2309,"dry_mv":2500,"wet_mv":780}}}}"#,
        );
        assert_eq!(changes, []);
        assert!(rejected["readings"]["moisture-01"]["calibration"].is_string());
    }

    #[test]
    fn the_last_of_a_repeated_reading_or_setting_counts() {
        let first = r#"{"calibration":{"dry_mv":2309,"wet_mv":780}}"#;
        let last = r#"{"calibration":{"dry_mv":2500,"wet_mv":900}}"#;
        let expected = [Calibration::new(2500, 900).unwrap()];
        for payload in [
            format!(r#"{{"readings":{{"moisture-01":{first},"moisture-01":{last}}}}}"#),
            r#"{"readings":{"moisture-01":{"calibration":7,"calibration":{"dry_mv":2500,"wet_mv":900}}}}"#.to_owned(),
        ] {
            let (changes, rejected) = run(&payload);
            assert_eq!(changes, expected, "{payload}");
            assert_eq!(rejected, json!({}), "{payload}");
        }
    }

    #[test]
    fn report_lists_defaults_until_a_calibration_is_saved() {
        let slots = slots(["moisture-01"]);
        let outcome = Ok(Rejected::default());
        assert_eq!(
            report(&slots, &outcome, FIXTURE_TS),
            r#"{"applied":{"readings":{"moisture-01":{"calibration":{"dry_mv":2309,"wet_mv":780}}}},"defaults":["moisture-01"],"rejected":{},"ts":1082728800}"#
        );
        slots.each()[0].set_saved(FIXTURE_DEFAULT);
        assert!(report(&slots, &outcome, FIXTURE_TS).contains(r#""defaults":[]"#));
    }

    #[test]
    fn report_of_a_refused_document_says_why() {
        let report = report(
            &slots([]),
            &Err(DocumentError::TooBig { bytes: 2048 }),
            FIXTURE_TS,
        );
        assert_eq!(
            report,
            r#"{"applied":{"readings":{}},"defaults":[],"error":"the document is too big: 2048 bytes","rejected":{},"ts":1082728800}"#
        );
    }

    #[test]
    fn a_failed_save_is_reported() {
        let mut rejected = Rejected::default();
        rejected.refuse_calibration("moisture-01", "couldn't be saved");
        assert_eq!(
            Value::Object(rejected.parts),
            json!({ "readings": { "moisture-01": { "calibration": "couldn't be saved" } } })
        );
    }

    #[test]
    #[should_panic(expected = "1 to 15 bytes")]
    fn a_name_too_long_to_save_is_refused() {
        let _slot = slot("moisture-sensor-01");
    }

    #[test]
    #[should_panic(expected = "the same name")]
    fn a_repeated_name_is_refused() {
        let _slots = slots(["a", "moisture-01", "moisture-01"]);
    }
}

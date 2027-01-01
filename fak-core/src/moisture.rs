//! Turns the moisture sensor's voltage into a percentage.
//!
//! In this file, `mv` means millivolt.
//! The moisture sensor returns a reading in millivolts, which the hardware ADC translates to a numeric value
use thiserror::Error;

/// The dry and wet readings of one sensor, used as the two ends of its scale.
#[derive(Debug, PartialEq, Clone, Copy, Eq)]
pub struct Calibration {
    dry_mv: u16,
    wet_mv: u16,
}

/// The highest reading a calibration accepts, in millivolts.
/// The sensor outputs at most 3.0 V.
/// The ADC of an ESP32-C3 can stop lower, at a voltage that depends on the chip, so this limit only catches typing errors.
pub const MAX_MV: u16 = 3000;

/// The smallest distance between the dry and the wet reading, in millivolts.
/// With less, the noise of the sensor moves the percentage by several points.
pub const MIN_SPAN_MV: u16 = 100;

/// Why a [`Calibration`] could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CalibrationError {
    /// The dry reading was not above the wet one. A capacitive sensor gives a
    /// lower voltage the wetter it is.
    #[error("dry reading ({dry_mv} mV) must be above wet reading ({wet_mv} mV)")]
    DryNotAboveWet {
        /// The dry reading that was passed, in millivolts.
        dry_mv: u16,
        /// The wet reading that was passed, in millivolts.
        wet_mv: u16,
    },
    /// The dry reading was above [`MAX_MV`], which the sensor can't output.
    #[error("dry reading ({dry_mv} mV) must be at most {MAX_MV} mV")]
    TooHigh {
        /// The dry reading that was passed, in millivolts.
        dry_mv: u16,
    },
    /// The two readings were closer than [`MIN_SPAN_MV`].
    #[error(
        "dry reading ({dry_mv} mV) must be at least {MIN_SPAN_MV} mV above wet reading ({wet_mv} mV)"
    )]
    SpanTooNarrow {
        /// The dry reading that was passed, in millivolts.
        dry_mv: u16,
        /// The wet reading that was passed, in millivolts.
        wet_mv: u16,
    },
}

impl Calibration {
    /// Builds a calibration from the readings of a dry and a wet sensor.
    /// A Calibration ensures that the values you pass as bounds are correctly setup.
    ///
    /// # Errors
    ///
    /// - [`CalibrationError::DryNotAboveWet`] if `dry_mv` is not greater than `wet_mv`.
    /// - [`CalibrationError::TooHigh`] if `dry_mv` is above [`MAX_MV`].
    /// - [`CalibrationError::SpanTooNarrow`] if the two are closer than [`MIN_SPAN_MV`].
    pub const fn new(dry_mv: u16, wet_mv: u16) -> Result<Calibration, CalibrationError> {
        if dry_mv <= wet_mv {
            return Err(CalibrationError::DryNotAboveWet { dry_mv, wet_mv });
        }
        if dry_mv > MAX_MV {
            return Err(CalibrationError::TooHigh { dry_mv });
        }
        if dry_mv - wet_mv < MIN_SPAN_MV {
            return Err(CalibrationError::SpanTooNarrow { dry_mv, wet_mv });
        }
        Ok(Calibration { dry_mv, wet_mv })
    }

    /// The reading of a dry sensor, in millivolts.
    #[must_use]
    pub const fn dry_mv(self) -> u16 {
        self.dry_mv
    }

    /// The reading of a wet sensor, in millivolts.
    #[must_use]
    pub const fn wet_mv(self) -> u16 {
        self.wet_mv
    }

    /// Both readings in one number, the dry one in the high half.
    /// Flash storage writes one number whole or not at all, so a power cut never saves only one reading.
    #[must_use]
    pub fn to_u32(self) -> u32 {
        (u32::from(self.dry_mv) << 16) | u32::from(self.wet_mv)
    }

    /// Reads back a number made by [`Calibration::to_u32`].
    ///
    /// # Errors
    ///
    /// The same as [`Calibration::new`], for a number that holds no valid calibration.
    pub fn from_u32(packed: u32) -> Result<Calibration, CalibrationError> {
        let [dry_high, dry_low, wet_high, wet_low] = packed.to_be_bytes();
        Self::new(
            u16::from_be_bytes([dry_high, dry_low]),
            u16::from_be_bytes([wet_high, wet_low]),
        )
    }

    /// Returns the percent of humidity from a raw `mv` reading.
    /// If you read [min-max_normalization](https://en.wikipedia.org/wiki/Feature_scaling#Rescaling_(min-max_normalization))
    /// you will find out this function is a Min-max rescaling of `mv` from `[wet_mv, dry_mv]` to `[100, 0]`
    /// Keep in mind a lower voltage means wetter soil
    ///
    /// # Panics
    ///
    /// In practice, never.
    /// `percent` is always a value between 0 and 100, so the conversion to u8 is guaranteed
    ///
    /// # Examples
    ///
    /// ```
    /// use fak_core::moisture::{Calibration, CalibrationError};
    ///
    /// let calibration = Calibration::new(2309, 780)?;
    /// assert_eq!(calibration.percent(780), 100);
    ///
    /// # // Why this Ok? See https://doc.rust-lang.org/rustdoc/write-documentation/documentation-tests.html#using--in-doc-tests
    /// # Ok::<(), CalibrationError>(())
    /// ```
    #[must_use] // Why would you call this function otherwise?
    pub fn percent(&self, mv: u16) -> u8 {
        // Restricts the reading to be between the possible values
        let clamped = mv.clamp(self.wet_mv, self.dry_mv);
        let from_dry = u32::from(self.dry_mv - clamped);
        // The denominator from the formula (   max(x) - min(x)  )
        let span = u32::from(self.dry_mv - self.wet_mv);
        let percent = from_dry * 100 / span;
        u8::try_from(percent).expect(
            "percent is at most 100 because clamped >= wet_mv . This expect will never happen.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DRY_MV: u16 = 2309;
    const WET_MV: u16 = 780;
    const FIXTURE_CALIBRATION: Calibration = match Calibration::new(DRY_MV, WET_MV) {
        Ok(cal) => cal,
        Err(_) => {
            panic!("fixture calibration: the dry reading value must be above the wet reading value")
        }
    };

    #[test]
    fn percent_at_dry_bound_is_0() {
        assert_eq!(FIXTURE_CALIBRATION.percent(DRY_MV), 0);
    }

    #[test]
    fn percent_at_wet_bound_is_100() {
        assert_eq!(FIXTURE_CALIBRATION.percent(WET_MV), 100);
    }

    #[test]
    fn percent_above_dry_bound_clamps_to_0() {
        assert_eq!(FIXTURE_CALIBRATION.percent(DRY_MV + 500), 0);
    }

    #[test]
    fn percent_below_wet_bound_clamps_to_100() {
        assert_eq!(FIXTURE_CALIBRATION.percent(WET_MV - 500), 100);
    }

    #[test]
    fn percent_at_midpoint_is_50() {
        // (2309 + 780) / 2 = 1544; (2309 - 1544) * 100 / (2309 - 780) = 76500 / 1529 = 50
        let midpoint = u16::midpoint(DRY_MV, WET_MV);
        assert_eq!(FIXTURE_CALIBRATION.percent(midpoint), 50);
    }

    #[test]
    fn zero_millivolts_is_100_percent() {
        assert_eq!(FIXTURE_CALIBRATION.percent(0), 100);
    }

    #[test]
    fn new_rejects_dry_below_wet() {
        assert_eq!(
            Calibration::new(780, 2309),
            Err(CalibrationError::DryNotAboveWet {
                dry_mv: 780,
                wet_mv: 2309
            })
        );
    }

    #[test]
    fn new_rejects_equal_readings() {
        assert_eq!(
            Calibration::new(1000, 1000),
            Err(CalibrationError::DryNotAboveWet {
                dry_mv: 1000,
                wet_mv: 1000
            })
        );
    }

    #[test]
    fn new_rejects_a_dry_reading_the_sensor_cannot_give() {
        assert!(Calibration::new(MAX_MV, WET_MV).is_ok());
        assert_eq!(
            Calibration::new(23090, WET_MV),
            Err(CalibrationError::TooHigh { dry_mv: 23090 })
        );
    }

    #[test]
    fn new_rejects_a_narrow_span() {
        assert!(Calibration::new(WET_MV + MIN_SPAN_MV, WET_MV).is_ok());
        assert_eq!(
            Calibration::new(781, 780),
            Err(CalibrationError::SpanTooNarrow {
                dry_mv: 781,
                wet_mv: 780
            })
        );
    }

    #[test]
    fn packed_round_trip() {
        assert_eq!(FIXTURE_CALIBRATION.to_u32(), 0x0905_030C);
        assert_eq!(
            Calibration::from_u32(FIXTURE_CALIBRATION.to_u32()),
            Ok(FIXTURE_CALIBRATION)
        );
        assert!(Calibration::from_u32(0).is_err());
        assert!(Calibration::from_u32(u32::MAX).is_err());
    }

    #[test]
    fn error_message_names_both_values() {
        let error = Calibration::new(780, 2309).unwrap_err();
        assert_eq!(
            error.to_string(),
            "dry reading (780 mV) must be above wet reading (2309 mV)"
        );
    }
}

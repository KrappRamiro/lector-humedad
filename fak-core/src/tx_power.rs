//! The cap on the WiFi transmit power, checked against the range the driver accepts.
//!
//! `esp_wifi_set_max_tx_power` takes the power in units of 0.25 dBm and rejects values outside 8 to 84 (2 dBm to 20 dBm), per `esp_wifi.h` in ESP-IDF v6.1.
//! A rejected value fails the WiFi setup with `E-16` on every boot.
//! [`TxPower::new`] is a `const fn`, so a device that builds its power in a `const` gets that failure at build time instead.
//!
//! ```
//! use fak_core::tx_power::TxPower;
//!
//! // 30 quarters of a dBm, 7.5 dBm, which the driver rounds down to 7 dBm.
//! const POWER: TxPower = match TxPower::new(30) {
//!     Ok(power) => power,
//!     Err(_) => panic!("the WiFi power must be 8 to 84"),
//! };
//! assert_eq!(POWER.quarter_dbm(), 30);
//! assert!(TxPower::new(85).is_err());
//! ```

use thiserror::Error;

/// A WiFi transmit power the driver accepts, in units of 0.25 dBm.
///
/// The driver rounds it down to a supported step (`esp_wifi.h` in ESP-IDF v6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TxPower(i8);

/// Why a [`TxPower`] could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TxPowerError {
    /// The value is outside [`TxPower::MIN`] to [`TxPower::MAX`].
    #[error("WiFi transmit power {quarter_dbm} must be {min} to {max} (units of 0.25 dBm)", min = TxPower::MIN, max = TxPower::MAX)]
    OutOfRange {
        /// The value that was passed, in units of 0.25 dBm.
        quarter_dbm: i8,
    },
}

impl TxPower {
    /// The lowest value the driver accepts, 2 dBm.
    pub const MIN: i8 = 8;
    /// The highest value the driver accepts, 20 dBm.
    pub const MAX: i8 = 84;

    /// Builds a power from a value in units of 0.25 dBm.
    ///
    /// # Errors
    ///
    /// Returns [`TxPowerError::OutOfRange`] if `quarter_dbm` is below [`Self::MIN`] or above [`Self::MAX`].
    pub const fn new(quarter_dbm: i8) -> Result<Self, TxPowerError> {
        if quarter_dbm < Self::MIN || quarter_dbm > Self::MAX {
            return Err(TxPowerError::OutOfRange { quarter_dbm });
        }
        Ok(Self(quarter_dbm))
    }

    /// The value in units of 0.25 dBm, as `esp_wifi_set_max_tx_power` takes it.
    #[must_use]
    pub const fn quarter_dbm(self) -> i8 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_both_ends_of_the_range() {
        assert_eq!(TxPower::new(8).map(TxPower::quarter_dbm), Ok(8));
        assert_eq!(TxPower::new(84).map(TxPower::quarter_dbm), Ok(84));
    }

    #[test]
    fn rejects_values_outside_the_range() {
        for quarter_dbm in [i8::MIN, -1, 0, 7, 85, i8::MAX] {
            assert_eq!(
                TxPower::new(quarter_dbm),
                Err(TxPowerError::OutOfRange { quarter_dbm })
            );
        }
    }

    #[test]
    fn error_message_states_the_range() {
        let error = TxPower::new(90).unwrap_err();
        assert_eq!(
            error.to_string(),
            "WiFi transmit power 90 must be 8 to 84 (units of 0.25 dBm)"
        );
    }
}

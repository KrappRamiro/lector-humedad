//! The ADC1 driver that analog sensors share.
//!
//! Call [`adc1`] once with the `ADC1` peripheral, and keep the driver in `main`.
//! Each analog sensor, such as the moisture sensor in the `moisture` feature, borrows it for its own channel.

use esp_idf_svc::{
    hal::adc::{ADC1, ADCU1, oneshot::AdcDriver},
    sys::EspError,
};
use fak_core::fault::{Fault, HardwareFault, HasFault};

/// Why the ADC1 driver couldn't be created.
#[derive(Debug, thiserror::Error)]
pub enum AdcError {
    /// The oneshot driver of ADC1 couldn't be created.
    /// `adc_oneshot_new_unit` failed, for example because the unit is already in use.
    #[error("creating the ADC1 driver")]
    Driver(#[source] EspError),
}

impl HasFault for AdcError {
    /// The code this failure shows on the display.
    fn fault(&self) -> Fault {
        Fault::Hardware(match self {
            Self::Driver(_) => HardwareFault::Adc1,
        })
    }
}

/// Creates the oneshot driver of ADC1.
///
/// The driver owns the ADC unit, and each sensor borrows it for its own channel.
/// The ESP32-C3 has one usable unit, ADC1, which serves GPIO0 to GPIO4.
/// ADC2 exists, but Espressif advises against it,
/// see <https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32c3/03-errata-description/index.html>.
///
/// # Errors
///
/// Returns [`AdcError::Driver`] when ESP-IDF can't create the driver.
pub fn adc1(adc: ADC1<'static>) -> Result<AdcDriver<'static, ADCU1>, AdcError> {
    AdcDriver::new(adc).map_err(AdcError::Driver)
}

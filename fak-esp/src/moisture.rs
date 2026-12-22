//! The capacitive soil moisture sensor, sampled through the ADC.
//! Its readings go to a [`LatestGauge`].
//!
//! Create the ADC1 driver with [`adc1`](crate::adc::adc1), then build a [`MoistureSensor`] with [`MoistureSensor::new`] on a pin and a borrow of that driver.
//! Run [`MoistureSensor::run`] as a task with a [`LatestGauge`].
//! It never returns: it samples forever, and a failed sample is stored as no reading.
//! The display and publish tasks read the gauge, so they never touch the sensor.

use std::time::{SystemTime, SystemTimeError, UNIX_EPOCH};

use embassy_time::{Duration, Timer};
use esp_idf_svc::{
    hal::{
        adc::{
            AdcChannel, attenuation,
            oneshot::{AdcChannelDriver, AdcDriver, config::AdcChannelConfig},
        },
        gpio::ADCPin,
    },
    sys::EspError,
};
use fak_core::{
    fault::{Fault, HardwareFault, HasFault},
    gauge::{LatestGauge, Reading, Value},
    moisture::Calibration,
};

/// The failure that stops the device while setting up the sensor.
#[derive(Debug, thiserror::Error)]
pub enum MoistureError {
    /// The ADC channel of the sensor pin couldn't be configured.
    /// `AdcChannelDriver::new` failed while resetting the pin, creating the calibration converter,
    /// or configuring the attenuation and width of the channel.
    #[error("setting up the moisture sensor's ADC channel")]
    Channel(#[source] EspError),
}

impl HasFault for MoistureError {
    /// The code this failure shows on the display.
    fn fault(&self) -> Fault {
        Fault::Hardware(match self {
            Self::Channel(_) => HardwareFault::MoistureChannel,
        })
    }
}

/// A failed sample. `run` logs it and keeps going, so it stays private.
/// The messages print the cause, because `run` logs only this error and never walks its source chain.
#[derive(Debug, thiserror::Error)]
enum SampleError {
    #[error("reading the ADC: {0}")]
    Adc(#[from] EspError),
    #[error("reading the system clock: {0}")]
    Clock(#[from] SystemTimeError),
}

/// One sample: the reading the gauge stores, plus what the sensor measured before converting, for the debug log.
#[derive(Clone, Copy, Debug)]
struct Sample {
    millivolts: u16,
    percent: u8,
    reading: Reading,
}

/// Reads the soil moisture sensor through one ADC channel.
///
/// - `Pin`: the physical pin on the board.
/// - `AdcUnit`: the ADC hardware block in the chip (ADC1).
/// - `AdcChannel`: a pin plus the ADC unit it is wired to. Generic `C` below.
/// - `AdcDriver`: a claim over a whole ADC unit, independent of any pin.
/// - `AdcChannelDriver`: the same, but for one channel.
///
/// See `docs/notes/adc-types.md` for how these types fit together.
pub struct MoistureSensor<'d, C: AdcChannel> {
    calibration: Calibration,
    /// Borrows the `AdcDriver` instead of owning it: one ADC unit serves several
    /// pins, so an owner would lock the others out.
    /// `AdcChannelDriver`'s third parameter accepts anything that borrows as
    /// `AdcDriver`; we pass `&AdcDriver`.
    adc_channel_driver: AdcChannelDriver<'d, C, &'d AdcDriver<'d, C::AdcUnit>>,
    /// Time between samples
    refresh_interval: Duration,
}

impl<'d, C: AdcChannel> MoistureSensor<'d, C> {
    /// Configures the ADC channel of `pin` and creates the sensor.
    ///
    /// # Errors
    ///
    /// Returns [`MoistureError::Channel`] when the ADC channel can't be configured.
    pub fn new(
        calibration: Calibration,
        // Any pin wired to the ADC channel `C`.
        pin: impl ADCPin<AdcChannel = C> + 'd,
        // The ADC unit that channel belongs to.
        adc: &'d AdcDriver<'d, C::AdcUnit>,
        refresh_interval: Duration,
    ) -> Result<Self, MoistureError> {
        // `DB_12` is the widest input range; the sensor outputs up to 3.0 V.
        let adc_config = AdcChannelConfig {
            attenuation: attenuation::DB_12,
            ..Default::default()
        };

        let adc_channel_driver =
            AdcChannelDriver::new(adc, pin, &adc_config).map_err(MoistureError::Channel)?;

        Ok(Self {
            calibration,
            adc_channel_driver,
            refresh_interval,
        })
    }

    fn sample(&mut self) -> Result<Sample, SampleError> {
        const READING_ITERATIONS: u32 = 30;
        let mut total_sum: u32 = 0;
        for _ in 0..READING_ITERATIONS {
            let reading = self.adc_channel_driver.read()?;
            total_sum += u32::from(reading);
        }
        let reading_avg = u16::try_from(total_sum / READING_ITERATIONS)
            .expect("The average of u16 readings fits inside a u16. This expect will never happen");
        let percent_moisture = self.calibration.percent(reading_avg);
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();

        Ok(Sample {
            millivolts: reading_avg,
            percent: percent_moisture,
            reading: Reading {
                value: Value::from(percent_moisture),
                ts: timestamp,
            },
        })
    }

    /// Samples the sensor forever, storing each result in `gauge`.
    /// A failed sample is logged once and stored as no reading, and sampling goes on.
    pub async fn run(&mut self, gauge: &LatestGauge) {
        let mut failing = false;
        loop {
            let reading = match self.sample() {
                Ok(sample) => {
                    if failing {
                        log::warn!("Moisture sensor recovered");
                        failing = false;
                    }

                    log::debug!(
                        "Read {} mV, which is {}% moisture",
                        sample.millivolts,
                        sample.percent
                    );
                    Some(sample.reading)
                }
                Err(e) => {
                    if !failing {
                        log::warn!("Moisture sensor read failed: {e:#}");
                        failing = true;
                    }
                    None
                }
            };
            gauge.store(reading);
            Timer::after(self.refresh_interval).await;
        }
    }
}

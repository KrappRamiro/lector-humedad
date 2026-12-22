//! The TM1637 4-digit 7-segment display.
//!
//! The TM1637 uses its own 2-wire CLK/DIO protocol, which is not I2C.

use super::Draw;
use esp_idf_svc::{
    hal::gpio::{GpioError, InputOutput, InputPin, Output, OutputPin, PinDriver, Pull},
    sys::EspError,
};
use fak_core::{
    fault::{Fault, HardwareFault, HasFault},
    readout::{FOUR_DIGITS, NumericScreen, Readout},
};
use thiserror::Error;
use tm1637_embedded_hal::{TM1637, TM1637Builder, tokens::Async};

pub use tm1637_embedded_hal::Brightness;

/// The raw driver type of a 4-digit TM1637 on two GPIO pins.
type Tm1637Display = TM1637<
    4,
    Async,
    PinDriver<'static, Output>,
    PinDriver<'static, InputOutput>,
    embassy_time::Delay,
>;

/// A failure while setting up the display.
#[derive(Debug, Error)]
pub enum DisplayError {
    /// The CLK pin couldn't be set as an output.
    #[error("setting up the TM1637 CLK pin")]
    ClkPin(#[source] EspError),
    /// The DIO pin couldn't be set as an open-drain input-output with a pull-up.
    #[error("setting up the TM1637 DIO pin")]
    DioPin(#[source] EspError),
    /// The driver's `init` failed: a pin write failed, or no display answered on DIO (`Ack`).
    /// The driver error implements only `Debug`, so it is printed in the message instead of being a source.
    #[error("initializing the TM1637: {0:?}")]
    Init(tm1637_embedded_hal::Error<GpioError>),
}

impl HasFault for DisplayError {
    /// The code of this failure.
    /// None of them reaches the display, because the display is what failed.
    /// The buzzer sounds it, if the device set one up before the display.
    fn fault(&self) -> Fault {
        Fault::Hardware(match self {
            Self::ClkPin(_) => HardwareFault::DisplayClkPin,
            Self::DioPin(_) => HardwareFault::DisplayDioPin,
            Self::Init(_) => HardwareFault::DisplayInit,
        })
    }
}

/// The TM1637 as a [`NumericScreen`] and a [`Draw`].
/// It is a newtype so this crate can implement the `fak-core` traits on the driver type.
pub struct Tm1637Screen(Tm1637Display);

impl Tm1637Screen {
    /// Sets CLK as an output and DIO as open-drain, builds the driver, and runs its `init`.
    /// `init` fails with an ACK error when no display answers on DIO.
    ///
    /// # Errors
    ///
    /// Returns the [`DisplayError`] variant of the step that failed.
    pub async fn new(
        clk: impl OutputPin + 'static,
        dio: impl InputPin + OutputPin + 'static,
        brightness: Brightness,
    ) -> Result<Self, DisplayError> {
        let clk = PinDriver::output(clk).map_err(DisplayError::ClkPin)?;
        // Open-drain with a pull-up, so the display can pull DIO low to acknowledge each byte.
        let dio = PinDriver::input_output_od(dio, Pull::Up).map_err(DisplayError::DioPin)?;
        // `4` is the digit count of the module.
        let mut display = TM1637Builder::new(clk, dio, embassy_time::Delay)
            .brightness(brightness)
            .build_async::<4>();
        display.init().await.map_err(DisplayError::Init)?;
        Ok(Self(display))
    }
}

impl NumericScreen for Tm1637Screen {
    type Number = i16;
    const DRAWABLE_RANGE: core::ops::RangeInclusive<Self::Number> = FOUR_DIGITS;
}

impl Draw for Tm1637Screen {
    type Error = tm1637_embedded_hal::Error<GpioError>;

    async fn show(&mut self, readout: Readout<Self::Number>) -> Result<(), Self::Error> {
        let word = match readout {
            Readout::Number(n) => return self.0.options().r_i16_4(n).display().await,
            Readout::TooHigh => "HIGH",
            Readout::TooLow => "  LO",
            Readout::On => "  On",
            Readout::Off => " OFF",
            Readout::NoReading => "----",
            Readout::Fault(fault) => {
                // The crate font draws `B` like `8` and has no `D`, so those two use the lowercase glyphs.
                let text: String = fault
                    .to_string()
                    .chars()
                    .map(|c| match c {
                        'B' => 'b',
                        'D' => 'd',
                        other => other,
                    })
                    .collect();
                return self.0.options().str(&text).display().await;
            }
        };
        self.0.options().str(word).display().await
    }
}

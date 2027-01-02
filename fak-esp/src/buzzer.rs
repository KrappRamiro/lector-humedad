//! A buzzer that sounds the fault code in Morse before a restart.
//!
//! Two kinds of buzzer exist, and both types here are a [`Beeper`]:
//!
//! - [`ActiveBuzzer`]: the buzzer has its own oscillator, so it sounds while its pin is high.
//! - [`PassiveBuzzer`]: the buzzer has no oscillator, so it needs a square wave.
//!   The LEDC peripheral (the ESP32 PWM generator) makes the wave.
//!   It can be a piezo or an electromagnetic one, whose coil needs a transistor between the pin and the buzzer.
//!
//! The device builds the one it has wired and passes it to [`crate::restart::fail`].

use esp_idf_svc::{
    hal::{
        gpio::{Output, OutputPin, PinDriver},
        ledc::{
            LedcChannel, LedcDriver, LedcTimer, LedcTimerDriver, LowSpeed, config::TimerConfig,
        },
        units::Hertz,
    },
    sys::EspError,
};
use fak_core::{
    fault::{Fault, HardwareFault, HasFault},
    morse::Beeper,
};
use thiserror::Error;

/// A failure while setting up the buzzer.
#[derive(Debug, Error)]
pub enum BuzzerError {
    /// The active buzzer pin couldn't be set as an output, or driven low.
    #[error("setting up the buzzer pin")]
    Pin(#[source] EspError),
    /// The LEDC timer of the passive buzzer couldn't be configured.
    #[error("setting up the buzzer LEDC timer")]
    Timer(#[source] EspError),
    /// The LEDC channel of the passive buzzer couldn't be configured on its pin.
    #[error("setting up the buzzer LEDC channel")]
    Channel(#[source] EspError),
}

impl HasFault for BuzzerError {
    /// The code this failure shows on the display.
    fn fault(&self) -> Fault {
        Fault::Hardware(match self {
            Self::Pin(_) => HardwareFault::BuzzerPin,
            Self::Timer(_) => HardwareFault::BuzzerTimer,
            Self::Channel(_) => HardwareFault::BuzzerChannel,
        })
    }
}

/// A buzzer with its own oscillator: it sounds while the pin is high.
pub struct ActiveBuzzer(PinDriver<'static, Output>);

impl ActiveBuzzer {
    /// Sets `pin` as an output and drives it low, so the buzzer starts silent.
    ///
    /// # Errors
    ///
    /// Returns [`BuzzerError::Pin`] if either step fails.
    pub fn new(pin: impl OutputPin + 'static) -> Result<Self, BuzzerError> {
        let mut pin = PinDriver::output(pin).map_err(BuzzerError::Pin)?;
        pin.set_low().map_err(BuzzerError::Pin)?;
        Ok(Self(pin))
    }
}

impl Beeper for ActiveBuzzer {
    type Error = EspError;

    fn set(&mut self, on: bool) -> Result<(), Self::Error> {
        if on {
            self.0.set_high()
        } else {
            self.0.set_low()
        }
    }
}

/// A buzzer without an oscillator, driven with a square wave from the LEDC peripheral.
/// The ESP32-C3 has only low-speed LEDC timers and channels.
pub struct PassiveBuzzer {
    /// Declared before `_timer`, so it drops first.
    channel: LedcDriver<'static>,
    /// Kept alive while the channel runs: dropping it resets the timer and stops the wave.
    _timer: LedcTimerDriver<'static, LowSpeed>,
}

impl PassiveBuzzer {
    /// Configures `timer` at `frequency_hz` and `channel` on `pin`, with the buzzer silent (duty 0).
    ///
    /// `frequency_hz` is the tone. A buzzer sounds loudest at its resonant frequency, which its datasheet gives.
    ///
    /// # Errors
    ///
    /// Returns the [`BuzzerError`] variant of the step that failed.
    pub fn new<T, C>(
        timer: T,
        channel: C,
        pin: impl OutputPin + 'static,
        frequency_hz: u32,
    ) -> Result<Self, BuzzerError>
    where
        T: LedcTimer<SpeedMode = LowSpeed> + 'static,
        C: LedcChannel<SpeedMode = LowSpeed> + 'static,
    {
        let config = TimerConfig::default().frequency(Hertz(frequency_hz));
        let timer = LedcTimerDriver::new(timer, &config).map_err(BuzzerError::Timer)?;
        let channel = LedcDriver::new(channel, &timer, pin).map_err(BuzzerError::Channel)?;
        Ok(Self {
            channel,
            _timer: timer,
        })
    }
}

impl Beeper for PassiveBuzzer {
    type Error = EspError;

    /// A 50 % duty cycle gives the loudest square wave; 0 % is silence.
    fn set(&mut self, on: bool) -> Result<(), Self::Error> {
        let duty = if on {
            self.channel.get_max_duty() / 2
        } else {
            0
        };
        self.channel.set_duty(duty)
    }
}

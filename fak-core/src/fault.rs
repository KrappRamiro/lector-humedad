//! Failures that stop the device, and the error code each one shows on the display.
//!
//! Codes are two hex digits, shown as `E-` and the digits in uppercase, like `E-1B`.
//! Each area takes whole blocks of 16 codes, so its first digit tells the area:
//!
//! | Codes | Area |
//! |---|---|
//! | `E-01` to `E-0F` | [`BootFault`] |
//! | `E-10` to `E-1F` | [`WifiFault`] |
//! | `E-20` to `E-2F` | [`SntpFault`] |
//! | `E-30` to `E-3F` | [`MqttFault`] |
//! | `E-40` to `E-7F` | [`HardwareFault`]: display `E-40` to `E-47`, ADC `E-48` to `E-4F`, buzzer `E-50` to `E-57` |
//! | `E-80` to `E-8F` | [`TaskFault`] |
//! | `E-90` to `E-EF` | Not yet defined |
//! | `E-F0` to `E-FF` | [`DeviceFault`], for logic that only one device has |
//!
//! `E-00` is reserved for a future error, and no variant uses it.
//!
//! `docs/error-codes.md` explains each code: what it means, when it happens, and what to check.
//! A test fails if a code has no row there.

use std::fmt;

/// Why the device stopped.
/// Shown on the display as `E-` and two hex digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// A boot step before the network, `E-01` to `E-0F`.
    Boot(BootFault),
    /// A WiFi step, `E-10` to `E-1F`.
    Wifi(WifiFault),
    /// An SNTP step, `E-20` to `E-2F`.
    Sntp(SntpFault),
    /// An MQTT step, `E-30` to `E-3F`.
    Mqtt(MqttFault),
    /// A shared hardware part, `E-40` to `E-7F`.
    Hardware(HardwareFault),
    /// A task that should run forever ended, `E-80` to `E-8F`.
    Task(TaskFault),
    /// A failure in logic that only one device has, `E-F0` to `E-FF`.
    Device(DeviceFault),
}

impl Fault {
    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Fault::Boot(f) => f.code(),
            Fault::Wifi(f) => f.code(),
            Fault::Sntp(f) => f.code(),
            Fault::Mqtt(f) => f.code(),
            Fault::Hardware(f) => f.code(),
            Fault::Task(f) => f.code(),
            Fault::Device(f) => f.code(),
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "E-{:02X}", self.code())
    }
}

/// An error that knows the code it shows on the display.
///
/// Every public error of `fak-esp` implements it.
/// The restart functions in `fak-esp` take such an error and read its code from it.
///
/// ```
/// use fak_core::fault::{Fault, HasFault, TaskFault};
///
/// #[derive(Debug, thiserror::Error)]
/// #[error("the sensor task ended")]
/// struct SensorEnded;
///
/// impl HasFault for SensorEnded {
///     fn fault(&self) -> Fault {
///         Fault::Task(TaskFault::Sensor)
///     }
/// }
///
/// assert_eq!(SensorEnded.fault().to_string(), "E-80");
/// ```
pub trait HasFault {
    /// The code this failure shows on the display.
    fn fault(&self) -> Fault;
}

/// Boot steps that run before the network, `E-01` to `E-0F`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootFault {
    /// Taking the peripherals, `E-01`.
    Peripherals,
    /// Taking the system event loop, `E-02`.
    EventLoop,
    /// Taking the default NVS partition, `E-03`.
    Nvs,
}

impl BootFault {
    /// Every variant, for the tests that check the code table.
    pub const ALL: [Self; 3] = [Self::Peripherals, Self::EventLoop, Self::Nvs];

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Peripherals => 0x01,
            Self::EventLoop => 0x02,
            Self::Nvs => 0x03,
        }
    }
}

/// WiFi steps, `E-10` to `E-1F`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiFault {
    /// Creating the WiFi driver, `E-10`.
    CreateDriver,
    /// Wrapping the WiFi driver, `E-11`.
    WrapDriver,
    /// SSID longer than 32 bytes, `E-12`.
    SsidTooLong,
    /// Password longer than 64 bytes, `E-13`.
    PasswordTooLong,
    /// Setting the WiFi configuration, `E-14`.
    SetConfiguration,
    /// Starting the WiFi driver, `E-15`.
    StartDriver,
    /// Setting the WiFi max transmit power, `E-16`.
    TxPower,
    /// No association after every attempt, `E-17`.
    Associate,
    /// No IP address after every attempt, `E-18`.
    IpAddress,
    /// Reading the station IP address, `E-19`.
    IpInfo,
    /// Reading the station MAC address, `E-1A`.
    Mac,
    /// The link stayed down too long while running, `E-1B`.
    LinkLost,
}

impl WifiFault {
    /// Every variant, for the tests that check the code table.
    pub const ALL: [Self; 12] = [
        Self::CreateDriver,
        Self::WrapDriver,
        Self::SsidTooLong,
        Self::PasswordTooLong,
        Self::SetConfiguration,
        Self::StartDriver,
        Self::TxPower,
        Self::Associate,
        Self::IpAddress,
        Self::IpInfo,
        Self::Mac,
        Self::LinkLost,
    ];

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::CreateDriver => 0x10,
            Self::WrapDriver => 0x11,
            Self::SsidTooLong => 0x12,
            Self::PasswordTooLong => 0x13,
            Self::SetConfiguration => 0x14,
            Self::StartDriver => 0x15,
            Self::TxPower => 0x16,
            Self::Associate => 0x17,
            Self::IpAddress => 0x18,
            Self::IpInfo => 0x19,
            Self::Mac => 0x1A,
            Self::LinkLost => 0x1B,
        }
    }
}

/// SNTP steps, `E-20` to `E-2F`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SntpFault {
    /// Starting the SNTP client, `E-20`.
    Start,
    /// The clock didn't sync in time, `E-21`.
    Timeout,
}

impl SntpFault {
    /// Every variant, for the tests that check the code table.
    pub const ALL: [Self; 2] = [Self::Start, Self::Timeout];

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Start => 0x20,
            Self::Timeout => 0x21,
        }
    }
}

/// MQTT steps, `E-30` to `E-3F`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MqttFault {
    /// Creating the MQTT client, `E-30`.
    Client,
    /// Spawning the MQTT thread, `E-31`.
    Thread,
    /// The broker didn't accept the connection in time, `E-32`.
    BrokerTimeout,
}

impl MqttFault {
    /// Every variant, for the tests that check the code table.
    pub const ALL: [Self; 3] = [Self::Client, Self::Thread, Self::BrokerTimeout];

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Client => 0x30,
            Self::Thread => 0x31,
            Self::BrokerTimeout => 0x32,
        }
    }
}

/// Shared hardware parts, `E-40` to `E-7F`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareFault {
    /// The TM1637 CLK pin, `E-40`.
    DisplayClkPin,
    /// The TM1637 DIO pin, `E-41`.
    DisplayDioPin,
    /// The TM1637 init, `E-42`.
    DisplayInit,
    /// Creating the ADC1 driver, `E-48`.
    /// ESP-IDF couldn't create the ADC1 oneshot unit (`adc_oneshot_new_unit`), for example because the unit is already in use.
    Adc1,
    /// Setting up the moisture sensor ADC channel, `E-49`.
    /// Resetting the pin, creating the calibration converter, or configuring the channel's attenuation and width failed.
    /// The pin and the attenuation are fixed in the code, so this is a code or configuration bug.
    MoistureChannel,
    /// Setting up the active buzzer pin, `E-50`.
    BuzzerPin,
    /// Setting up the LEDC timer of the passive buzzer, `E-51`.
    BuzzerTimer,
    /// Setting up the LEDC channel of the passive buzzer, `E-52`.
    BuzzerChannel,
}

impl HardwareFault {
    /// Every variant, for the tests that check the code table.
    pub const ALL: [Self; 8] = [
        Self::DisplayClkPin,
        Self::DisplayDioPin,
        Self::DisplayInit,
        Self::Adc1,
        Self::MoistureChannel,
        Self::BuzzerPin,
        Self::BuzzerTimer,
        Self::BuzzerChannel,
    ];

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::DisplayClkPin => 0x40,
            Self::DisplayDioPin => 0x41,
            Self::DisplayInit => 0x42,
            Self::Adc1 => 0x48,
            Self::MoistureChannel => 0x49,
            Self::BuzzerPin => 0x50,
            Self::BuzzerTimer => 0x51,
            Self::BuzzerChannel => 0x52,
        }
    }
}

/// Tasks that should run forever and ended, `E-80` to `E-8F`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskFault {
    /// A sensor task ended, `E-80`.
    Sensor,
    /// The display task ended, `E-81`.
    Display,
    /// The publish task ended, `E-82`.
    Publish,
    /// The runtime configuration task ended, `E-83`.
    Config,
    /// The sound task ended, `E-84`.
    Sound,
    /// The metrics task ended, `E-85`.
    Metrics,
    /// The task that runs the commands of the switches ended, `E-86`.
    Switch,
}

impl TaskFault {
    /// Every variant, for the tests that check the code table.
    pub const ALL: [Self; 7] = [
        Self::Sensor,
        Self::Display,
        Self::Publish,
        Self::Config,
        Self::Sound,
        Self::Metrics,
        Self::Switch,
    ];

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Sensor => 0x80,
            Self::Display => 0x81,
            Self::Publish => 0x82,
            Self::Config => 0x83,
            Self::Sound => 0x84,
            Self::Metrics => 0x85,
            Self::Switch => 0x86,
        }
    }
}

/// A code for a failure in logic that only one device has, from `0xF0` to `0xFF`.
/// Reusable hardware and tasks get a shared code instead.
/// Its constructor rejects the shared codes, so a device code can't collide with one.
///
/// Build it in a `const`, so a code outside the range fails the build instead of the device:
///
/// ```
/// use fak_core::fault::{DeviceFault, Fault};
///
/// const MY_FAULT: DeviceFault = match DeviceFault::new(0xF0) {
///     Ok(fault) => fault,
///     Err(_) => panic!("device fault code is outside 0xF0 to 0xFF"),
/// };
///
/// assert_eq!(Fault::Device(MY_FAULT).to_string(), "E-F0");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceFault(u8);

/// Why a [`DeviceFault`] couldn't be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DeviceFaultError {
    /// The code is outside `0xF0..=0xFF`.
    #[error("device fault code {code:#04X} is outside 0xF0 to 0xFF")]
    OutOfRange {
        /// The rejected code.
        code: u8,
    },
}

impl DeviceFault {
    /// Builds a device code.
    /// Use it in a `const` with a `match` and `panic!`, so a bad code fails the build.
    ///
    /// # Errors
    ///
    /// Returns [`DeviceFaultError::OutOfRange`] if `code` is not in `0xF0..=0xFF`.
    pub const fn new(code: u8) -> Result<Self, DeviceFaultError> {
        if code >= 0xF0 {
            Ok(Self(code))
        } else {
            Err(DeviceFaultError::OutOfRange { code })
        }
    }

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn all_in(codes: impl IntoIterator<Item = u8>, block: std::ops::RangeInclusive<u8>) -> bool {
        codes.into_iter().all(|code| block.contains(&code))
    }

    #[test]
    fn codes_lie_in_their_block() {
        assert!(all_in(BootFault::ALL.map(BootFault::code), 0x01..=0x0F));
        assert!(all_in(WifiFault::ALL.map(WifiFault::code), 0x10..=0x1F));
        assert!(all_in(SntpFault::ALL.map(SntpFault::code), 0x20..=0x2F));
        assert!(all_in(MqttFault::ALL.map(MqttFault::code), 0x30..=0x3F));
        assert!(all_in(
            HardwareFault::ALL.map(HardwareFault::code),
            0x40..=0x7F
        ));
        assert!(all_in(TaskFault::ALL.map(TaskFault::code), 0x80..=0x8F));
    }

    #[test]
    fn hardware_codes_lie_in_their_part() {
        use HardwareFault as H;
        let display = [H::DisplayClkPin, H::DisplayDioPin, H::DisplayInit];
        let adc = [H::Adc1, H::MoistureChannel];
        let buzzer = [H::BuzzerPin, H::BuzzerTimer, H::BuzzerChannel];
        assert!(all_in(display.map(H::code), 0x40..=0x47));
        assert!(all_in(adc.map(H::code), 0x48..=0x4F));
        assert!(all_in(buzzer.map(H::code), 0x50..=0x57));
    }

    #[test]
    fn shared_codes_are_unique() {
        let codes: Vec<u8> = BootFault::ALL
            .iter()
            .map(|f| f.code())
            .chain(WifiFault::ALL.iter().map(|f| f.code()))
            .chain(SntpFault::ALL.iter().map(|f| f.code()))
            .chain(MqttFault::ALL.iter().map(|f| f.code()))
            .chain(HardwareFault::ALL.iter().map(|f| f.code()))
            .chain(TaskFault::ALL.iter().map(|f| f.code()))
            .collect();
        let unique: HashSet<u8> = codes.iter().copied().collect();
        assert_eq!(unique.len(), codes.len());
    }

    #[test]
    fn table_codes() {
        assert_eq!(BootFault::Peripherals.code(), 0x01);
        assert_eq!(BootFault::EventLoop.code(), 0x02);
        assert_eq!(BootFault::Nvs.code(), 0x03);
        assert_eq!(WifiFault::CreateDriver.code(), 0x10);
        assert_eq!(WifiFault::WrapDriver.code(), 0x11);
        assert_eq!(WifiFault::SsidTooLong.code(), 0x12);
        assert_eq!(WifiFault::PasswordTooLong.code(), 0x13);
        assert_eq!(WifiFault::SetConfiguration.code(), 0x14);
        assert_eq!(WifiFault::StartDriver.code(), 0x15);
        assert_eq!(WifiFault::TxPower.code(), 0x16);
        assert_eq!(WifiFault::Associate.code(), 0x17);
        assert_eq!(WifiFault::IpAddress.code(), 0x18);
        assert_eq!(WifiFault::IpInfo.code(), 0x19);
        assert_eq!(WifiFault::Mac.code(), 0x1A);
        assert_eq!(WifiFault::LinkLost.code(), 0x1B);
        assert_eq!(SntpFault::Start.code(), 0x20);
        assert_eq!(SntpFault::Timeout.code(), 0x21);
        assert_eq!(MqttFault::Client.code(), 0x30);
        assert_eq!(MqttFault::Thread.code(), 0x31);
        assert_eq!(MqttFault::BrokerTimeout.code(), 0x32);
        assert_eq!(HardwareFault::DisplayClkPin.code(), 0x40);
        assert_eq!(HardwareFault::DisplayDioPin.code(), 0x41);
        assert_eq!(HardwareFault::DisplayInit.code(), 0x42);
        assert_eq!(HardwareFault::Adc1.code(), 0x48);
        assert_eq!(HardwareFault::MoistureChannel.code(), 0x49);
        assert_eq!(HardwareFault::BuzzerPin.code(), 0x50);
        assert_eq!(HardwareFault::BuzzerTimer.code(), 0x51);
        assert_eq!(HardwareFault::BuzzerChannel.code(), 0x52);
        assert_eq!(TaskFault::Sensor.code(), 0x80);
        assert_eq!(TaskFault::Display.code(), 0x81);
        assert_eq!(TaskFault::Publish.code(), 0x82);
        assert_eq!(TaskFault::Config.code(), 0x83);
        assert_eq!(TaskFault::Sound.code(), 0x84);
    }

    #[test]
    #[expect(
        clippy::let_underscore_must_use,
        reason = "each closure is only an exhaustive match, never called"
    )]
    fn all_lists_every_variant() {
        // Each match names every variant and has no `_` arm.
        // A new variant breaks the build at its match, so update that area's count below and its `ALL`.
        const BOOT: usize = 3;
        const WIFI: usize = 12;
        const SNTP: usize = 2;
        const MQTT: usize = 3;
        const HARDWARE: usize = 8;
        const TASK: usize = 7;
        fn check<T: Copy + PartialEq + std::fmt::Debug>(all: &[T], count: usize) {
            assert_eq!(all.len(), count);
            for (i, a) in all.iter().enumerate() {
                assert!(!all[..i].contains(a), "{a:?} is listed twice");
            }
        }
        let _ = |f: BootFault| match f {
            BootFault::Peripherals | BootFault::EventLoop | BootFault::Nvs => (),
        };
        check(&BootFault::ALL, BOOT);
        let _ = |f: WifiFault| match f {
            WifiFault::CreateDriver
            | WifiFault::WrapDriver
            | WifiFault::SsidTooLong
            | WifiFault::PasswordTooLong
            | WifiFault::SetConfiguration
            | WifiFault::StartDriver
            | WifiFault::TxPower
            | WifiFault::Associate
            | WifiFault::IpAddress
            | WifiFault::IpInfo
            | WifiFault::Mac
            | WifiFault::LinkLost => (),
        };
        check(&WifiFault::ALL, WIFI);
        let _ = |f: SntpFault| match f {
            SntpFault::Start | SntpFault::Timeout => (),
        };
        check(&SntpFault::ALL, SNTP);
        let _ = |f: MqttFault| match f {
            MqttFault::Client | MqttFault::Thread | MqttFault::BrokerTimeout => (),
        };
        check(&MqttFault::ALL, MQTT);
        let _ = |f: HardwareFault| match f {
            HardwareFault::DisplayClkPin
            | HardwareFault::DisplayDioPin
            | HardwareFault::DisplayInit
            | HardwareFault::Adc1
            | HardwareFault::MoistureChannel
            | HardwareFault::BuzzerPin
            | HardwareFault::BuzzerTimer
            | HardwareFault::BuzzerChannel => (),
        };
        check(&HardwareFault::ALL, HARDWARE);
        let _ = |f: TaskFault| match f {
            TaskFault::Sensor
            | TaskFault::Display
            | TaskFault::Publish
            | TaskFault::Config
            | TaskFault::Sound
            | TaskFault::Metrics
            | TaskFault::Switch => (),
        };
        check(&TaskFault::ALL, TASK);
    }

    #[test]
    fn displays_two_uppercase_hex_digits() -> Result<(), DeviceFaultError> {
        assert_eq!(Fault::Boot(BootFault::Nvs).to_string(), "E-03");
        assert_eq!(Fault::Wifi(WifiFault::Associate).to_string(), "E-17");
        assert_eq!(Fault::Wifi(WifiFault::LinkLost).to_string(), "E-1B");
        assert_eq!(Fault::Device(DeviceFault::new(0xFB)?).to_string(), "E-FB");
        Ok(())
    }

    #[test]
    fn error_code_doc_has_one_row_per_code() {
        let doc = include_str!("../../docs/error-codes.md");
        let rows: Vec<&str> = doc
            .lines()
            .filter(|line| line.starts_with("| `E-"))
            .collect();
        let codes: Vec<u8> = BootFault::ALL
            .map(BootFault::code)
            .into_iter()
            .chain(WifiFault::ALL.map(WifiFault::code))
            .chain(SntpFault::ALL.map(SntpFault::code))
            .chain(MqttFault::ALL.map(MqttFault::code))
            .chain(HardwareFault::ALL.map(HardwareFault::code))
            .chain(TaskFault::ALL.map(TaskFault::code))
            .collect();
        for code in &codes {
            let row = format!("| `E-{code:02X}` |");
            let count = rows.iter().filter(|r| r.starts_with(&row)).count();
            assert_eq!(
                count, 1,
                "docs/error-codes.md needs one row for E-{code:02X}"
            );
        }
        assert_eq!(
            rows.len(),
            codes.len(),
            "docs/error-codes.md has a row for an unknown code"
        );
    }

    #[test]
    fn no_variant_uses_zero() {
        let shared = [
            &BootFault::ALL.map(BootFault::code)[..],
            &WifiFault::ALL.map(WifiFault::code),
            &SntpFault::ALL.map(SntpFault::code),
            &MqttFault::ALL.map(MqttFault::code),
            &HardwareFault::ALL.map(HardwareFault::code),
            &TaskFault::ALL.map(TaskFault::code),
        ];
        assert!(shared.iter().all(|codes| !codes.contains(&0)));
    }

    #[test]
    fn device_fault_accepts_its_range() -> Result<(), DeviceFaultError> {
        assert!(DeviceFault::new(0xF0).is_ok());
        assert!(DeviceFault::new(0xFF).is_ok());
        assert_eq!(Fault::Device(DeviceFault::new(0xF0)?).to_string(), "E-F0");
        Ok(())
    }

    #[test]
    fn device_fault_rejects_shared_codes() {
        assert!(matches!(
            DeviceFault::new(0xEF),
            Err(DeviceFaultError::OutOfRange { .. })
        ));
        assert!(matches!(
            DeviceFault::new(0x00),
            Err(DeviceFaultError::OutOfRange { .. })
        ));
        assert_eq!(
            DeviceFaultError::OutOfRange { code: 0xEF }.to_string(),
            "device fault code 0xEF is outside 0xF0 to 0xFF"
        );
    }
}

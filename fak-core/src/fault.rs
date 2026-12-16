//! Failures that stop the device, and the error code each one shows on the display.
//!
//! Codes are grouped in tens per area.
//! `E-00` is not used, because a zero reads as "no error".
//! Codes `E-70` to `E-99` belong to each device ([`DeviceFault`]).

use std::fmt;

/// Why the device stopped.
/// Shown on the display as `E-NN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// A boot step before the network, `E-01` to `E-09`.
    Boot(BootFault),
    /// A WiFi step, `E-10` to `E-29`.
    Wifi(WifiFault),
    /// An SNTP step, `E-30` to `E-39`.
    Sntp(SntpFault),
    /// An MQTT step, `E-40` to `E-49`.
    Mqtt(MqttFault),
    /// A shared hardware part, `E-50` to `E-59`.
    Hardware(HardwareFault),
    /// A task that should run forever ended, `E-60` to `E-69`.
    Task(TaskFault),
    /// A failure that one device defines for its own hardware, `E-70` to `E-99`.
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
        write!(f, "E-{:02}", self.code())
    }
}

/// Boot steps that run before the network, `E-01` to `E-09`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootFault {
    /// Setting the log levels, `E-01`.
    LogLevels,
    /// Taking the peripherals, `E-02`.
    Peripherals,
    /// Taking the system event loop, `E-03`.
    EventLoop,
    /// Taking the default NVS partition, `E-04`.
    Nvs,
}

impl BootFault {
    /// Every variant, for the tests that check the code table.
    pub const ALL: [Self; 4] = [
        Self::LogLevels,
        Self::Peripherals,
        Self::EventLoop,
        Self::Nvs,
    ];

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::LogLevels => 1,
            Self::Peripherals => 2,
            Self::EventLoop => 3,
            Self::Nvs => 4,
        }
    }
}

/// WiFi steps, `E-10` to `E-29`.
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
    /// Reading the station MAC address, `E-20`.
    Mac,
    /// The link stayed down too long while running, `E-21`.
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
            Self::CreateDriver => 10,
            Self::WrapDriver => 11,
            Self::SsidTooLong => 12,
            Self::PasswordTooLong => 13,
            Self::SetConfiguration => 14,
            Self::StartDriver => 15,
            Self::TxPower => 16,
            Self::Associate => 17,
            Self::IpAddress => 18,
            Self::IpInfo => 19,
            Self::Mac => 20,
            Self::LinkLost => 21,
        }
    }
}

/// SNTP steps, `E-30` to `E-39`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SntpFault {
    /// Starting the SNTP client, `E-30`.
    Start,
    /// The clock didn't sync in time, `E-31`.
    Timeout,
    /// Reading the system clock after the sync, `E-32`.
    Clock,
}

impl SntpFault {
    /// Every variant, for the tests that check the code table.
    pub const ALL: [Self; 3] = [Self::Start, Self::Timeout, Self::Clock];

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Start => 30,
            Self::Timeout => 31,
            Self::Clock => 32,
        }
    }
}

/// MQTT steps, `E-40` to `E-49`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MqttFault {
    /// Creating the MQTT client, `E-40`.
    Client,
    /// Spawning the MQTT thread, `E-41`.
    Thread,
    /// The broker didn't accept the connection in time, `E-42`.
    BrokerTimeout,
    /// A command name that can't be a topic segment, `E-43`.
    CommandName,
}

impl MqttFault {
    /// Every variant, for the tests that check the code table.
    pub const ALL: [Self; 4] = [
        Self::Client,
        Self::Thread,
        Self::BrokerTimeout,
        Self::CommandName,
    ];

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Client => 40,
            Self::Thread => 41,
            Self::BrokerTimeout => 42,
            Self::CommandName => 43,
        }
    }
}

/// Shared hardware parts, `E-50` to `E-59`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareFault {
    /// The TM1637 CLK pin, `E-50`.
    DisplayClkPin,
    /// The TM1637 DIO pin, `E-51`.
    DisplayDioPin,
    /// The TM1637 init, `E-52`.
    DisplayInit,
    /// Creating the ADC1 driver, `E-55`.
    Adc1,
    /// The moisture sensor ADC channel, `E-56`.
    MoistureChannel,
}

impl HardwareFault {
    /// Every variant, for the tests that check the code table.
    pub const ALL: [Self; 5] = [
        Self::DisplayClkPin,
        Self::DisplayDioPin,
        Self::DisplayInit,
        Self::Adc1,
        Self::MoistureChannel,
    ];

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::DisplayClkPin => 50,
            Self::DisplayDioPin => 51,
            Self::DisplayInit => 52,
            Self::Adc1 => 55,
            Self::MoistureChannel => 56,
        }
    }
}

/// Tasks that should run forever and ended, `E-60` to `E-69`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskFault {
    /// A sensor task ended, `E-60`.
    Sensor,
    /// The display task ended, `E-61`.
    Display,
    /// The publish task ended, `E-62`.
    Publish,
}

impl TaskFault {
    /// Every variant, for the tests that check the code table.
    pub const ALL: [Self; 3] = [Self::Sensor, Self::Display, Self::Publish];

    /// The number shown after `E-`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Sensor => 60,
            Self::Display => 61,
            Self::Publish => 62,
        }
    }
}

/// A code a device defines for its own failures, from 70 to 99.
/// Its constructor rejects the shared codes, so a device code can't collide with one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceFault(u8);

/// Why a [`DeviceFault`] couldn't be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DeviceFaultError {
    /// The code is outside `70..=99`.
    #[error("device fault code {code} is outside 70 to 99")]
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
    /// Returns [`DeviceFaultError::OutOfRange`] if `code` is not in `70..=99`.
    pub const fn new(code: u8) -> Result<Self, DeviceFaultError> {
        if matches!(code, 70..=99) {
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

    #[test]
    fn codes_lie_in_their_area() {
        assert!(BootFault::ALL.iter().all(|f| (1..=9).contains(&f.code())));
        assert!(WifiFault::ALL.iter().all(|f| (10..=29).contains(&f.code())));
        assert!(SntpFault::ALL.iter().all(|f| (30..=39).contains(&f.code())));
        assert!(MqttFault::ALL.iter().all(|f| (40..=49).contains(&f.code())));
        assert!(
            HardwareFault::ALL
                .iter()
                .all(|f| (50..=59).contains(&f.code()))
        );
        assert!(TaskFault::ALL.iter().all(|f| (60..=69).contains(&f.code())));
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
        assert_eq!(BootFault::LogLevels.code(), 1);
        assert_eq!(BootFault::Peripherals.code(), 2);
        assert_eq!(BootFault::EventLoop.code(), 3);
        assert_eq!(BootFault::Nvs.code(), 4);
        assert_eq!(WifiFault::CreateDriver.code(), 10);
        assert_eq!(WifiFault::WrapDriver.code(), 11);
        assert_eq!(WifiFault::SsidTooLong.code(), 12);
        assert_eq!(WifiFault::PasswordTooLong.code(), 13);
        assert_eq!(WifiFault::SetConfiguration.code(), 14);
        assert_eq!(WifiFault::StartDriver.code(), 15);
        assert_eq!(WifiFault::TxPower.code(), 16);
        assert_eq!(WifiFault::Associate.code(), 17);
        assert_eq!(WifiFault::IpAddress.code(), 18);
        assert_eq!(WifiFault::IpInfo.code(), 19);
        assert_eq!(WifiFault::Mac.code(), 20);
        assert_eq!(WifiFault::LinkLost.code(), 21);
        assert_eq!(SntpFault::Start.code(), 30);
        assert_eq!(SntpFault::Timeout.code(), 31);
        assert_eq!(SntpFault::Clock.code(), 32);
        assert_eq!(MqttFault::Client.code(), 40);
        assert_eq!(MqttFault::Thread.code(), 41);
        assert_eq!(MqttFault::BrokerTimeout.code(), 42);
        assert_eq!(MqttFault::CommandName.code(), 43);
        assert_eq!(HardwareFault::DisplayClkPin.code(), 50);
        assert_eq!(HardwareFault::DisplayDioPin.code(), 51);
        assert_eq!(HardwareFault::DisplayInit.code(), 52);
        assert_eq!(HardwareFault::Adc1.code(), 55);
        assert_eq!(HardwareFault::MoistureChannel.code(), 56);
        assert_eq!(TaskFault::Sensor.code(), 60);
        assert_eq!(TaskFault::Display.code(), 61);
        assert_eq!(TaskFault::Publish.code(), 62);
    }

    #[test]
    fn all_lists_every_variant() {
        // Each match names every variant and has no `_` arm.
        // A new variant breaks the build at its match, so update that area's count below and its `ALL`.
        const BOOT: usize = 4;
        const WIFI: usize = 12;
        const SNTP: usize = 3;
        const MQTT: usize = 4;
        const HARDWARE: usize = 5;
        const TASK: usize = 3;
        fn check<T: Copy + PartialEq + std::fmt::Debug>(all: &[T], count: usize) {
            assert_eq!(all.len(), count);
            for (i, a) in all.iter().enumerate() {
                assert!(!all[..i].contains(a), "{a:?} is listed twice");
            }
        }
        let _ = |f: BootFault| match f {
            BootFault::LogLevels
            | BootFault::Peripherals
            | BootFault::EventLoop
            | BootFault::Nvs => (),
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
            SntpFault::Start | SntpFault::Timeout | SntpFault::Clock => (),
        };
        check(&SntpFault::ALL, SNTP);
        let _ = |f: MqttFault| match f {
            MqttFault::Client
            | MqttFault::Thread
            | MqttFault::BrokerTimeout
            | MqttFault::CommandName => (),
        };
        check(&MqttFault::ALL, MQTT);
        let _ = |f: HardwareFault| match f {
            HardwareFault::DisplayClkPin
            | HardwareFault::DisplayDioPin
            | HardwareFault::DisplayInit
            | HardwareFault::Adc1
            | HardwareFault::MoistureChannel => (),
        };
        check(&HardwareFault::ALL, HARDWARE);
        let _ = |f: TaskFault| match f {
            TaskFault::Sensor | TaskFault::Display | TaskFault::Publish => (),
        };
        check(&TaskFault::ALL, TASK);
    }

    #[test]
    fn displays_two_digits() {
        assert_eq!(Fault::Boot(BootFault::Nvs).to_string(), "E-04");
        assert_eq!(Fault::Wifi(WifiFault::Associate).to_string(), "E-17");
    }

    #[test]
    fn device_fault_accepts_its_range() -> Result<(), DeviceFaultError> {
        assert!(DeviceFault::new(70).is_ok());
        assert!(DeviceFault::new(99).is_ok());
        assert_eq!(Fault::Device(DeviceFault::new(70)?).to_string(), "E-70");
        Ok(())
    }

    #[test]
    fn device_fault_rejects_shared_and_too_big() {
        assert!(matches!(
            DeviceFault::new(69),
            Err(DeviceFaultError::OutOfRange { .. })
        ));
        assert!(matches!(
            DeviceFault::new(100),
            Err(DeviceFaultError::OutOfRange { .. })
        ));
    }
}

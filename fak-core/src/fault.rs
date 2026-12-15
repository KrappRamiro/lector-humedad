//! Setup failures and the error code each one shows on the display.

use std::fmt::{self};

/// A failure during network setup, shown on the display as `E-0n`, where n is the fault code
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The device could not join the WiFi network.
    Wifi,
    /// The clock could not be synced over SNTP.
    Sntp,
    /// The device could not connect to the MQTT broker.
    Mqtt,
}

impl Fault {
    /// The number shown after `E-`
    /// 1 for Wifi
    /// 2 for SNTP
    /// 3 for MQTT
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Fault::Wifi => 1,
            Fault::Sntp => 2,
            Fault::Mqtt => 3,
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "E-{:02}", self.code())
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn wifi_is_code_one() {
        assert_eq!(Fault::Wifi.code(), 1);
    }

    #[test]
    fn sntp_is_code_two() {
        assert_eq!(Fault::Sntp.code(), 2);
    }

    #[test]
    fn mqtt_is_code_three() {
        assert_eq!(Fault::Mqtt.code(), 3);
    }

    #[test]
    fn wifi_displays_as_e_01() {
        assert_eq!(Fault::Wifi.to_string(), "E-01");
    }

    #[test]
    fn sntp_displays_as_e_02() {
        assert_eq!(Fault::Sntp.to_string(), "E-02");
    }

    #[test]
    fn mqtt_displays_as_e_03() {
        assert_eq!(Fault::Mqtt.to_string(), "E-03");
    }
}

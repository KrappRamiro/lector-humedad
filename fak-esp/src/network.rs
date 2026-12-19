//! Brings the network up in order: WiFi, clock sync, then MQTT.
//!
//! Fill a [`Config`] from `cfg.toml`, and call [`setup`] once per boot.
//! It returns a `&'static mut` [`Network`]: `setup` leaks the value, so WiFi, SNTP and MQTT stay up without the caller keeping anything alive.
//! A failure returns a [`SetupError`], and [`SetupError::fault`] gives the code to show before the restart.
//! The order matters: the device ID comes from the WiFi MAC, and the readings need the synced clock for their timestamps.
//!
//! `Network::topics` holds the device ID and builds the topics, so the device never passes the ID around.
//!
//! After `setup`, the device runs [`wifi::monitor`] on `Network::wifi` as a task, so a dropped link reconnects.
//! It also passes `Network::mqtt` to [`mqtt::publish_loop`].
//! If `Config::commands` is not empty, it reads them with [`MqttHandle::receive_command`] in a task of its own.

use crate::{
    mqtt::{self, Broker, MqttError, MqttHandle},
    sntp::{self, SntpError},
    wifi::{self, Credentials, WifiError},
};
use embassy_time::Duration;
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    hal::modem::Modem,
    nvs::EspDefaultNvsPartition,
    sntp::EspSntp,
    sys::EspError,
    wifi::{EspWifi, WifiDeviceId},
};
use fak_core::{
    fault::{Fault, WifiFault},
    topics::{DeviceId, Topics},
};
use thiserror::Error;

/// How long setup waits for the MQTT broker to accept the connection.
const MQTT_CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// How long setup waits for the clock to sync.
/// The clock synced in about 6 s on the bench; 30 s leaves room for a slow network.
const SNTP_SYNC_TIMEOUT: Duration = Duration::from_secs(30);

/// What [`setup`] needs to reach the network, the time server and the broker.
///
/// It doesn't derive `Debug`: that would print the passwords.
#[derive(Clone, Copy)]
pub struct Config<'a> {
    /// The WiFi network to join.
    pub wifi: Credentials<'a>,
    /// Host name or IP address of the SNTP server.
    pub sntp_server: &'a str,
    /// The MQTT broker to connect to.
    pub broker: Broker<'a>,
    /// The cap on the WiFi transmit power, in units of 0.25 dBm (valid range 8 to 84).
    /// `None` leaves the driver default. See [`wifi::connect`].
    pub wifi_max_tx_power: Option<i8>,
    /// The command names the device accepts, for [`mqtt::start`].
    /// Each one is received on `fak/v1/devices/{device_id}/commands/{name}`.
    pub commands: &'static [&'static str],
}

/// What [`setup`] hands over once everything is connected.
///
/// It holds the WiFi driver, the SNTP client and the MQTT handle.
/// [`setup`] leaks it, so it can't be dropped and they stay up.
pub struct Network {
    /// The MQTT topics of the device.
    /// They hold the device ID, derived from the WiFi station MAC address.
    pub topics: Topics,
    /// The WiFi driver, for [`wifi::monitor`].
    pub wifi: EspWifi<'static>,
    /// The MQTT client handle, for publishing.
    pub mqtt: MqttHandle,
    /// Kept so the SNTP client stays alive and keeps the clock in sync.
    _sntp: EspSntp<'static>,
}

/// A failure in one step of [`setup`].
#[derive(Debug, Error)]
pub enum SetupError {
    /// Joining the WiFi network failed.
    #[error("connecting to WiFi")]
    Wifi(#[source] WifiError),
    /// The driver couldn't read the station MAC address, which the device ID comes from.
    #[error("reading the WiFi station MAC address")]
    Mac(#[source] EspError),
    /// The clock didn't sync.
    #[error("syncing time over SNTP")]
    Sntp(#[source] SntpError),
    /// The MQTT client didn't start, or the broker didn't accept it.
    #[error("connecting to the MQTT broker")]
    Mqtt(#[source] MqttError),
}

impl SetupError {
    /// The code this failure shows on the display.
    #[must_use]
    pub fn fault(&self) -> Fault {
        match self {
            Self::Wifi(e) => e.fault(),
            Self::Mac(_) => Fault::Wifi(WifiFault::Mac),
            Self::Sntp(e) => e.fault(),
            Self::Mqtt(e) => e.fault(),
        }
    }
}

/// Connects WiFi, derives the device ID from the station MAC address, syncs the clock, and connects MQTT.
///
/// `nvs` goes to [`wifi::connect`], which explains what it stores.
///
/// Call it once per boot.
/// The [`Network`] is leaked to get a `&'static mut`: it can't be dropped, so WiFi, SNTP and MQTT stay up for as long as the device runs.
///
/// # Errors
///
/// Returns the [`SetupError`] variant of the step that failed.
pub fn setup(
    config: &Config<'_>,
    modem: Modem<'static>,
    sysloop: EspSystemEventLoop,
    nvs: Option<EspDefaultNvsPartition>,
) -> Result<&'static mut Network, SetupError> {
    let wifi = wifi::connect(config.wifi, modem, sysloop, nvs, config.wifi_max_tx_power)
        .map_err(SetupError::Wifi)?;
    let mac = wifi.get_mac(WifiDeviceId::Sta).map_err(SetupError::Mac)?;
    let topics = Topics::new(DeviceId::from_mac(mac));
    log::info!("device id: {}", topics.device_id());

    let sntp = sntp::sync(config.sntp_server, SNTP_SYNC_TIMEOUT).map_err(SetupError::Sntp)?;

    let mqtt = mqtt::start(&topics, config.broker, config.commands).map_err(SetupError::Mqtt)?;
    mqtt.wait_connected(MQTT_CONNECT_TIMEOUT)
        .map_err(SetupError::Mqtt)?;

    // Leaked on purpose: dropping it would stop WiFi, SNTP and MQTT.
    Ok(Box::leak(Box::new(Network {
        topics,
        wifi,
        mqtt,
        _sntp: sntp,
    })))
}

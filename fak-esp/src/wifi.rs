//! WiFi station setup for the device.
//!
//! [`connect`] joins the network and returns the `EspWifi` driver once it has an IP address.
//! Keep that driver alive: dropping it stops WiFi.
//! Then run [`monitor`] on the driver as a task.
//! It reconnects after a drop, and returns [`WifiError::LinkDown`] when the link stays down for too long.
//! The decisions come from [`fak_core::wifi_link`], and this module carries them out.
//!
//! A device that uses [`network::setup`](crate::network::setup) doesn't call `connect` itself.

use embassy_time::{Duration, Instant, Timer};
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    hal::{delay::FreeRtos, modem::Modem},
    nvs::EspDefaultNvsPartition,
    sys::{EspError, esp, esp_wifi_set_max_tx_power},
    wifi::{AuthMethod, BlockingWifi, ClientConfiguration, Configuration, EspWifi},
};
use fak_core::fault::{Fault, HasFault, WifiFault};
use fak_core::tx_power::TxPower;
use fak_core::wifi_link::{Action, DOWN_LIMIT, WifiLinkMonitor};
use std::convert::Infallible;
use thiserror::Error;

/// How many times `connect` tries to join the network before giving up.
const MAX_CONNECT_ATTEMPTS: u8 = 5;

/// Pause between two connection attempts, in milliseconds.
const RETRY_DELAY_MS: u32 = 500;

/// How often `monitor` checks the wifi link
const CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// What [`connect`] needs to join a network.
///
/// It doesn't derive `Debug`: that would print the password.
/// [`connect`] checks only that each value fits the driver's field.
/// The caller validates the rest, for example the password length, at build time.
#[derive(Clone, Copy)]
pub struct Credentials<'a> {
    /// The network name, at most 32 bytes.
    pub ssid: &'a str,
    /// The WPA2 passphrase, 8 to 63 characters.
    /// The driver field holds at most 64 bytes, and 64 bytes would be read as a raw hex key.
    pub password: &'a str,
}

/// A failure while joining the WiFi network.
#[derive(Debug, Error)]
pub enum WifiError {
    /// `EspWifi::new` failed.
    #[error("creating the WiFi driver")]
    CreateDriver(#[source] EspError),
    /// `BlockingWifi::wrap` failed.
    #[error("wrapping the WiFi driver")]
    WrapDriver(#[source] EspError),
    /// The SSID doesn't fit the driver's 32-byte field.
    #[error("SSID is longer than 32 bytes")]
    SsidTooLong,
    /// The password doesn't fit the driver's 64-byte field.
    #[error("WiFi password is longer than 64 bytes")]
    PasswordTooLong,
    /// The driver rejected the configuration.
    #[error("setting the WiFi configuration")]
    SetConfiguration(#[source] EspError),
    /// The driver didn't start.
    #[error("starting the WiFi driver")]
    StartDriver(#[source] EspError),
    /// The driver rejected the transmit power.
    #[error("setting the WiFi max transmit power")]
    TxPower(#[source] EspError),
    /// The last attempt failed to associate with the access point.
    #[error("no association with the network after {attempts} attempts")]
    Associate {
        /// How many attempts were made.
        attempts: u8,
        /// The error of the last attempt.
        #[source]
        source: EspError,
    },
    /// The last attempt associated but got no IP address.
    #[error("no IP address after {attempts} attempts")]
    IpAddress {
        /// How many attempts were made.
        attempts: u8,
        /// The error of the last attempt.
        #[source]
        source: EspError,
    },
    /// Reading the station IP address failed.
    #[error("reading the station IP address")]
    IpInfo(#[source] EspError),
    /// The link stayed down for [`DOWN_LIMIT`], so [`monitor`] gave up.
    #[error("WiFi was down for {secs} s")]
    LinkDown {
        /// The limit the outage reached, in seconds ([`DOWN_LIMIT`]).
        secs: u64,
    },
}

impl HasFault for WifiError {
    /// The code this failure shows on the display.
    fn fault(&self) -> Fault {
        Fault::Wifi(match self {
            Self::CreateDriver(_) => WifiFault::CreateDriver,
            Self::WrapDriver(_) => WifiFault::WrapDriver,
            Self::SsidTooLong => WifiFault::SsidTooLong,
            Self::PasswordTooLong => WifiFault::PasswordTooLong,
            Self::SetConfiguration(_) => WifiFault::SetConfiguration,
            Self::StartDriver(_) => WifiFault::StartDriver,
            Self::TxPower(_) => WifiFault::TxPower,
            Self::Associate { .. } => WifiFault::Associate,
            Self::IpAddress { .. } => WifiFault::IpAddress,
            Self::IpInfo(_) => WifiFault::IpInfo,
            Self::LinkDown { .. } => WifiFault::LinkLost,
        })
    }
}

/// Connects to the given WiFi network and waits until it has an IP address.
///
/// `nvs` stores the RF calibration data, so later boots skip the full calibration.
/// With `None`, the driver runs a full calibration on every boot.
/// See <https://docs.espressif.com/projects/esp-idf/en/v6.1/esp32c3/api-guides/RF_calibration.html>
///
/// `max_tx_power` caps the transmit power with `esp_wifi_set_max_tx_power`.
/// [`TxPower`] holds only values in the range the driver accepts.
/// With `None`, the driver default stays and the call is skipped.
///
/// # Errors
///
/// Returns the [`WifiError`] variant of the step that failed.
pub fn connect(
    credentials: Credentials<'_>,
    modem: Modem<'static>, // singleton of the radio peripheral (WiFi + Bluetooth). EspWifi consumes it
    sysloop: EspSystemEventLoop, // a handle to the ESP-IDF event loop. Unlike Modem, it can be cloned to get another handle
    nvs: Option<EspDefaultNvsPartition>,
    max_tx_power: Option<TxPower>,
) -> Result<EspWifi<'static>, WifiError> {
    // driver wifi
    // EspWifi is a Rust layer that calls the C functions that talk to the WiFi hardware.
    // Those C functions publish their events to the event loop (EspSystemEventLoop).
    let mut esp_wifi =
        EspWifi::new(modem, sysloop.clone(), nvs).map_err(WifiError::CreateDriver)?;
    // wrapper wifi
    // BlockingWifi reads the event loop (EspSystemEventLoop) and blocks on each operation (start, connect, disconnect)
    let mut wifi = BlockingWifi::wrap(&mut esp_wifi, sysloop).map_err(WifiError::WrapDriver)?;

    // Config for wifi in STA mode (client mode)
    let config = Configuration::Client(ClientConfiguration {
        ssid: credentials
            .ssid
            .try_into()
            .map_err(|_| WifiError::SsidTooLong)?,
        password: credentials
            .password
            .try_into()
            .map_err(|_| WifiError::PasswordTooLong)?,
        auth_method: AuthMethod::WPA2Personal, // the weakest auth mode accepted.
        ..Default::default()
    });
    wifi.set_configuration(&config)
        .map_err(WifiError::SetConfiguration)?;
    wifi.start().map_err(WifiError::StartDriver)?;

    if let Some(power) = max_tx_power {
        // SAFETY: This is safe, because in the previous lines, the driver was initialized (EspWifi::new) and started (wifi.start), which the function requires.
        esp!(unsafe { esp_wifi_set_max_tx_power(power.quarter_dbm()) })
            .map_err(WifiError::TxPower)?;
    }

    // Logic for connecting to internet with retry incorporated
    for attempt in 1..=MAX_CONNECT_ATTEMPTS {
        log::info!("connecting to WiFi, attempt {attempt}/{MAX_CONNECT_ATTEMPTS}");
        let result = match wifi.connect() {
            Err(source) => Err(WifiError::Associate {
                attempts: attempt,
                source,
            }),
            // If everything ok, wait for DHCP and the underlying network interface
            Ok(()) => wifi.wait_netif_up().map_err(|source| WifiError::IpAddress {
                attempts: attempt,
                source,
            }),
        };

        match result {
            Ok(()) => break,
            Err(e) if attempt < MAX_CONNECT_ATTEMPTS => {
                // The variant's own message speaks of the last attempt, so name the step here.
                let step = if matches!(e, WifiError::IpAddress { .. }) {
                    "waiting for an IP address"
                } else {
                    "associating with the network"
                };
                let cause =
                    std::error::Error::source(&e).map_or_else(String::new, |s| format!(": {s}"));
                log::warn!("WiFi attempt {attempt} failed while {step}{cause}");
                // Leaves the driver in a clean "not connected" state for the next attempt.
                // This could help if, for example, wait_netif_up failed leaving us associated with the router, but without any IP
                // A failed disconnect must not end the retry loop, so log it and keep going.
                if let Err(e) = wifi.disconnect() {
                    log::warn!("disconnecting before retrying failed: {e}");
                }
                FreeRtos::delay_ms(RETRY_DELAY_MS);
            }
            Err(e) => return Err(e),
        }
    }

    let ip_info = wifi
        .wifi()
        .sta_netif()
        .get_ip_info()
        .map_err(WifiError::IpInfo)?;
    log::info!("WiFi up, IP {}", ip_info.ip);

    // In the end, EspWifi owns the connection.
    // As long as this value lives (and is not dropped), the connection stays alive.
    Ok(esp_wifi)
}

/// A change of the WiFi link that [`monitor`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkChange {
    /// The link went down, and the device starts to reconnect.
    Lost,
    /// The link is up again.
    Back,
}

/// Watches the wifi link forever.
/// Reconnects after a drop. Returns only when the link stayed down for [`DOWN_LIMIT`].
///
/// It calls `on_change` once per change. The call must return quickly, because it holds up every task.
/// A device with nothing to do there passes `|_| {}`.
///
/// # Errors
///
/// Returns [`WifiError::LinkDown`] when the link stayed down for `DOWN_LIMIT`.
pub async fn monitor(
    wifi: &mut EspWifi<'static>,
    mut on_change: impl FnMut(LinkChange),
) -> Result<Infallible, WifiError> {
    let mut link = WifiLinkMonitor::default();

    loop {
        Timer::after(CHECK_INTERVAL).await;

        // An error reading the state counts as down.
        let is_up = matches!(wifi.is_up(), Ok(true));
        // we need core::time::duration, and not embassy_time::Duration,
        // because fak_core uses core:: and not embassy_time::
        let now = core::time::Duration::from_millis(Instant::now().as_millis());

        match link.step(is_up, now) {
            Action::Wait => {}
            Action::Reconnect => {
                log::warn!("WiFi link lost, reconnecting");
                on_change(LinkChange::Lost);
                if let Err(e) = reconnect(wifi) {
                    log::warn!("Reconnecting to wifi failed: {e}");
                }
            }
            Action::Retry => {
                if let Err(e) = reconnect(wifi) {
                    log::debug!("Reconnecting to wifi failed again: {e}");
                }
            }
            Action::Recovered => {
                log::info!("Wifi link back");
                on_change(LinkChange::Back);
            }
            Action::Restart => {
                return Err(WifiError::LinkDown {
                    secs: DOWN_LIMIT.as_secs(),
                });
            }
        }
    }
}

fn reconnect(wifi: &mut EspWifi<'static>) -> Result<(), EspError> {
    if matches!(wifi.is_connected(), Ok(true)) {
        return Ok(());
    }
    wifi.connect()
}

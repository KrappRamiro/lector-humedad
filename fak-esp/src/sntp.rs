//! Sets the system clock from an SNTP server.
//!
//! [`sync`] starts the client and blocks until SNTP reports the sync completed, or fails after the timeout.
//! Call it after WiFi is up, because SNTP needs the network.
//! Keep the returned `EspSntp` alive, so the clock keeps syncing.
//! The readings' timestamps come from this clock, so nothing should publish before `sync` returns.

use embassy_time::Instant;
use esp_idf_svc::{
    hal::delay::FreeRtos,
    sntp::{EspSntp, SntpConf, SyncStatus},
    sys::EspError,
};
use fak_core::fault::{Fault, HasFault, SntpFault};
use std::time::{SystemTime, SystemTimeError, UNIX_EPOCH};
use thiserror::Error;

/// A failure while syncing the clock over SNTP.
#[derive(Debug, Error)]
pub enum SntpError {
    /// The SNTP client didn't start.
    #[error("starting the SNTP client")]
    Start(#[source] EspError),
    /// The clock didn't sync in time.
    #[error("the clock didn't sync within the deadline of {ms} ms")]
    Timeout {
        /// The deadline that passed, in milliseconds.
        ms: u64,
    },
    /// The system clock reads a time before 1970.
    #[error("reading the system clock after the SNTP sync")]
    Clock(#[source] SystemTimeError),
}

impl HasFault for SntpError {
    /// The code this failure shows on the display.
    fn fault(&self) -> Fault {
        Fault::Sntp(match self {
            Self::Start(_) => SntpFault::Start,
            Self::Timeout { .. } => SntpFault::Timeout,
            Self::Clock(_) => SntpFault::Clock,
        })
    }
}

/// Starts the SNTP client and waits until the clock has synced.
///
/// The returned client keeps the clock in sync. DO NOT drop it, it would stop the client.
///
/// `server` must be a bare hostname or IP address.
/// OK:
/// - `0.pool.ntp.org`
/// - `192.168.1.10`
///
/// WRONG:
/// - `ntp://0.pool.ntp.org`
/// - `0.pool.ntp.org:123`
/// - `https://etc.....`
///
/// # Errors
///
/// Returns [`SntpError::Start`] if the client can't start.
/// Returns [`SntpError::Timeout`] if the clock hasn't synced within `timeout`.
/// Returns [`SntpError::Clock`] if the system clock reads a time before 1970.
pub fn sync(server: &str, timeout: embassy_time::Duration) -> Result<EspSntp<'static>, SntpError> {
    // `servers` has one slot per CONFIG_LWIP_SNTP_MAX_SERVERS.
    // Filling only the first keeps this compiling if that option grows,
    // and the other slots keep esp-idf-svc's default pool servers as fallbacks.
    let mut conf = SntpConf::default();
    conf.servers[0] = server;

    let sntp = EspSntp::new(&conf).map_err(SntpError::Start)?;
    log::debug!("waiting for the clock to sync with {server}");

    let started = Instant::now();
    let deadline = started + timeout;
    loop {
        if sntp.get_sync_status() == SyncStatus::Completed {
            log::debug!("clock synced after {} ms", started.elapsed().as_millis());
            let unix_time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(SntpError::Clock)?;
            log::info!(
                "clock synced over SNTP: {} s since 1970 (UTC)",
                unix_time.as_secs()
            );
            return Ok(sntp);
        }
        if Instant::now() > deadline {
            return Err(SntpError::Timeout {
                ms: timeout.as_millis(),
            });
        }
        FreeRtos::delay_ms(100);
    }
}

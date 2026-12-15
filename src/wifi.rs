use embassy_time::{Duration, Instant, Timer};
use esp_idf_svc::{sys::EspError, wifi::EspWifi};
use fak_core::link::{Action, DOWN_LIMIT, LinkMonitor};
use fak_esp::restart;

/// How often `monitor` checks the wifi link
const CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// Watches the wifi link forever.
/// Reconnects after a drop, and restarts the board if the link stays down for `DOWN_LIMIT`
pub async fn monitor(wifi: &mut EspWifi<'static>) {
    let mut link = LinkMonitor::default();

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
                if let Err(e) = reconnect(wifi) {
                    log::warn!("Reconnecting to wifi failed: {e}");
                }
            }
            Action::Retry => {
                if let Err(e) = reconnect(wifi) {
                    log::debug!("Reconnecting to wifi failed again: {e}");
                }
            }
            Action::Recovered => log::info!("Wifi link back"),
            Action::Restart => restart::fail_and_restart(&anyhow::anyhow!(
                "WiFi was down for {} s",
                DOWN_LIMIT.as_secs()
            )),
        }
    }
}

fn reconnect(wifi: &mut EspWifi<'static>) -> Result<(), EspError> {
    if matches!(wifi.is_connected(), Ok(true)) {
        return Ok(());
    }
    wifi.connect()
}

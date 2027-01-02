//! Sends the health of the device on `meta/metrics`.
//!
//! Run [`metrics_loop`] as a task in every device.
//! A device runs without USB, so this is how its user sees a weak signal, a memory leak, or why it restarted.
//!
//! ```no_run
//! # use fak_core::fault::TaskFault;
//! # use fak_esp::{metrics, mqtt::MqttHandle, tasks};
//! # fn device(mqtt: &MqttHandle) {
//! let task = tasks::forever(TaskFault::Metrics, metrics::metrics_loop(mqtt));
//! # }
//! ```

use embassy_time::{Duration, Ticker};
use esp_idf_svc::{
    hal::reset::ResetReason,
    sys::{
        MALLOC_CAP_DEFAULT, esp, esp_get_free_heap_size, esp_get_minimum_free_heap_size,
        esp_timer_get_time, esp_wifi_sta_get_rssi, heap_caps_get_largest_free_block,
    },
};
use fak_core::meta::{self, Metrics};

use crate::{mqtt::MqttHandle, sntp};

/// How often the metrics are sent.
const METRICS_INTERVAL: Duration = Duration::from_secs(60);

/// Sends the metrics every minute.
/// [`network::setup`](crate::network::setup) sends the first ones as soon as the device connects.
pub async fn metrics_loop(mqtt: &MqttHandle) {
    let mut ticker = Ticker::every(METRICS_INTERVAL);
    loop {
        ticker.next().await;
        send(mqtt);
    }
}

/// Sends the metrics now. It never waits.
pub(crate) fn send(mqtt: &MqttHandle) {
    mqtt.send_metrics(meta::metrics(&read()));
}

fn read() -> Metrics {
    // SAFETY: these four only read counters and the lists of the heap, which locks itself.
    let (uptime_us, heap_free, heap_min_free, largest_block) = unsafe {
        (
            esp_timer_get_time(),
            esp_get_free_heap_size(),
            esp_get_minimum_free_heap_size(),
            heap_caps_get_largest_free_block(MALLOC_CAP_DEFAULT),
        )
    };
    Metrics {
        // The timer counts up from zero at boot, so it is never negative.
        uptime_s: u64::try_from(uptime_us).unwrap_or(0) / 1_000_000,
        rssi: rssi(),
        heap_free,
        heap_min_free,
        // `usize` is 32 bits on this chip.
        heap_largest_block: u32::try_from(largest_block).unwrap_or(u32::MAX),
        reset_reason: reset_reason_name(ResetReason::get()),
        ts: sntp::unix_secs(),
    }
}

/// The strength of the WiFi signal in dBm, or `None` while the device is not on a network.
fn rssi() -> Option<i32> {
    let mut rssi = 0;
    // SAFETY: the WiFi driver runs since `network::setup`, and it writes one `int` to a live variable.
    esp!(unsafe { esp_wifi_sta_get_rssi(&raw mut rssi) })
        .ok()
        .map(|()| rssi)
}

/// The name of `reason` in `meta/metrics`. The contract lists them all.
const fn reset_reason_name(reason: ResetReason) -> &'static str {
    match reason {
        ResetReason::Software => "software",
        ResetReason::ExternalPin => "external-pin",
        ResetReason::Watchdog => "watchdog",
        ResetReason::Sdio => "sdio",
        ResetReason::Panic => "panic",
        ResetReason::InterruptWatchdog => "interrupt-watchdog",
        ResetReason::PowerOn => "power-on",
        ResetReason::Unknown => "unknown",
        ResetReason::Brownout => "brownout",
        ResetReason::TaskWatchdog => "task-watchdog",
        ResetReason::DeepSleep => "deep-sleep",
        ResetReason::USBPeripheral => "usb",
        ResetReason::JTAG => "jtag",
        ResetReason::EfuseError => "efuse-error",
        ResetReason::PowerGlitch => "power-glitch",
        ResetReason::CPULockup => "cpu-lockup",
    }
}

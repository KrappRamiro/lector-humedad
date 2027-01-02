//! The JSON documents a device publishes about itself: `meta/identity`, `meta/capabilities` and `meta/metrics`.
//!
//! `serde_json` builds them, because text such as the zone can hold a quote.
//! A field that the device has no value for is left out, never `null`.
//!
//! ```
//! use fak_core::{actionable::Actionables, gauge::{GaugeSpec, LatestGauge}, meta};
//!
//! let gauge = LatestGauge::new(const { GaugeSpec::new("moisture-01", "%").with_range(0, 100) });
//! assert_eq!(
//!     meta::capabilities(&[&gauge], 60, 180, Actionables::NONE),
//!     r#"{"actionables":{},"readings":{"moisture-01":{"expiry_s":180,"interval_s":60,"max":100,"min":0,"unit":"%"}}}"#
//! );
//! ```

use serde_json::{Map, Value, json};

use crate::{
    actionable::{Actionables, SwitchState},
    gauge::Gauge,
    topics::DeviceId,
};

/// What a device is, for `meta/identity`.
#[derive(Debug, Clone, Copy)]
pub struct Identity<'a> {
    /// The kind of device, which is the name of its firmware, for example `lector-humedad`.
    pub device_type: &'a str,
    /// The chip, for example `esp32-c3`.
    pub model: &'a str,
    /// The version of the firmware.
    pub firmware_version: &'a str,
    /// Where the device is, if `cfg.toml` says it.
    pub zone: Option<&'a str>,
}

/// The payload of `meta/identity`. The device ID is the WiFi MAC address.
#[must_use]
pub fn identity(device_id: &DeviceId, identity: &Identity<'_>) -> String {
    let mut document = json!({
        "mac": device_id.as_str(),
        "device_type": identity.device_type,
        "model": identity.model,
        "firmware_version": identity.firmware_version,
    });
    if let Some(zone) = identity.zone {
        document["zone"] = zone.into();
    }
    document.to_string()
}

/// The payload of `meta/capabilities`: what the device measures and what it can do.
///
/// `interval_s` is how often each reading is published, and `expiry_s` is when the broker drops it.
#[must_use]
pub fn capabilities(
    gauges: &[&dyn Gauge],
    interval_s: u32,
    expiry_s: u32,
    actionables: Actionables,
) -> String {
    let readings: Map<String, Value> = gauges
        .iter()
        .map(|gauge| {
            let spec = gauge.spec();
            let mut reading = json!({ "interval_s": interval_s, "expiry_s": expiry_s });
            if let Some(unit) = spec.unit() {
                reading["unit"] = unit.into();
            }
            if let Some((min, max)) = spec.range() {
                reading["min"] = min.into();
                reading["max"] = max.into();
            }
            (spec.name().to_owned(), reading)
        })
        .collect();
    let actionables: Map<String, Value> = actionables
        .switches()
        .iter()
        .map(|switch| {
            let description = json!({
                "type": "switch",
                "values": SwitchState::ALL.map(SwitchState::as_str),
                "safe_value": switch.safe_value.as_str(),
            });
            (switch.id.to_owned(), description)
        })
        .collect();
    json!({ "readings": readings, "actionables": actionables }).to_string()
}

/// The health of the device, for `meta/metrics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    /// Seconds since the device booted.
    pub uptime_s: u64,
    /// The strength of the WiFi signal in dBm, or `None` if the driver can't tell.
    pub rssi: Option<i32>,
    /// Free memory now, in bytes.
    pub heap_free: u32,
    /// The least free memory since the device booted, in bytes.
    pub heap_min_free: u32,
    /// The largest free block of memory, in bytes.
    /// Much less than `heap_free` means the memory is fragmented, and a large allocation can fail.
    pub heap_largest_block: u32,
    /// Why the device booted the last time.
    pub reset_reason: &'static str,
    /// When the metrics were taken, in Unix seconds.
    pub ts: u64,
}

/// The payload of `meta/metrics`.
#[must_use]
pub fn metrics(metrics: &Metrics) -> String {
    let mut document = json!({
        "uptime_s": metrics.uptime_s,
        "heap_free": metrics.heap_free,
        "heap_min_free": metrics.heap_min_free,
        "heap_largest_block": metrics.heap_largest_block,
        "reset_reason": metrics.reset_reason,
        "ts": metrics.ts,
    });
    if let Some(rssi) = metrics.rssi {
        document["rssi"] = rssi.into();
    }
    document.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        actionable::Switch,
        gauge::{GaugeSpec, LatestGauge},
    };

    const FIXTURE_IDENTITY: Identity<'static> = Identity {
        device_type: "lector-humedad",
        model: "esp32-c3",
        firmware_version: "0.1.0",
        zone: Some("balcon"),
    };

    const FIXTURE_METRICS: Metrics = Metrics {
        uptime_s: 84021,
        rssi: Some(-67),
        heap_free: 142_000,
        heap_min_free: 120_000,
        heap_largest_block: 90_000,
        reset_reason: "power-on",
        ts: 1_082_728_800,
    };

    fn fixture_device_id() -> DeviceId {
        DeviceId::from_mac([0xa0, 0xb7, 0x65, 0x3f, 0x1c, 0x22])
    }

    fn parse(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn identity_payload() {
        assert_eq!(
            parse(&identity(&fixture_device_id(), &FIXTURE_IDENTITY)),
            json!({
                "mac": "a0b7653f1c22",
                "device_type": "lector-humedad",
                "model": "esp32-c3",
                "firmware_version": "0.1.0",
                "zone": "balcon"
            })
        );
    }

    #[test]
    fn identity_leaves_out_a_missing_zone() {
        let without_zone = Identity {
            zone: None,
            ..FIXTURE_IDENTITY
        };
        let document = parse(&identity(&fixture_device_id(), &without_zone));
        assert!(document.get("zone").is_none());
    }

    #[test]
    fn identity_escapes_the_zone() {
        let quoted = Identity {
            zone: Some(r#"the "big" bed \ 1"#),
            ..FIXTURE_IDENTITY
        };
        let document = parse(&identity(&fixture_device_id(), &quoted));
        assert_eq!(document["zone"], r#"the "big" bed \ 1"#);
    }

    #[test]
    fn capabilities_payload() {
        const ACTIONABLES: Actionables = match Actionables::new(&[Switch {
            id: "led",
            safe_value: SwitchState::Off,
        }]) {
            Some(actionables) => actionables,
            None => panic!("the fixture is valid"),
        };
        let percent = LatestGauge::new(GaugeSpec::new("moisture-01", "%").with_range(0, 100));
        let millivolts = LatestGauge::new(GaugeSpec::new("moisture-01-mv", "mV"));
        let door = LatestGauge::new(GaugeSpec::without_unit("door"));
        assert_eq!(
            parse(&capabilities(
                &[&percent, &millivolts, &door],
                60,
                180,
                ACTIONABLES
            )),
            json!({
                "readings": {
                    "moisture-01": { "unit": "%", "min": 0, "max": 100, "interval_s": 60, "expiry_s": 180 },
                    "moisture-01-mv": { "unit": "mV", "interval_s": 60, "expiry_s": 180 },
                    "door": { "interval_s": 60, "expiry_s": 180 }
                },
                "actionables": {
                    "led": { "type": "switch", "values": ["on", "off"], "safe_value": "off" }
                }
            })
        );
    }

    #[test]
    fn metrics_payload() {
        assert_eq!(
            parse(&metrics(&FIXTURE_METRICS)),
            json!({
                "uptime_s": 84021,
                "rssi": -67,
                "heap_free": 142_000,
                "heap_min_free": 120_000,
                "heap_largest_block": 90000,
                "reset_reason": "power-on",
                "ts": 1_082_728_800
            })
        );
    }

    #[test]
    fn metrics_leave_out_a_missing_rssi() {
        let without_rssi = Metrics {
            rssi: None,
            ..FIXTURE_METRICS
        };
        assert!(parse(&metrics(&without_rssi)).get("rssi").is_none());
    }
}

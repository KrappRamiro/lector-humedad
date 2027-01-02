//! Applies the settings that arrive over MQTT, keeps them in flash, and reports the ones in use.
//!
//! Run [`config_loop`] as a task in every device, also in one with nothing to set: it then refuses every setting with a reason.
//! Group the slots of the sensors in a [`CalibrationSlots`], load the saved values with [`SettingsStore::load`], and lend the slots to the sensors and to the loop.
//! The rules about what to accept are in [`fak_core::device_config`].
//!
//! ```no_run
//! # use esp_idf_svc::nvs::EspDefaultNvsPartition;
//! # use fak_core::{device_config::{CalibrationSlot, CalibrationSlots}, moisture::Calibration};
//! # use fak_esp::{device_config::{self, SettingsStore}, mqtt::MqttHandle};
//! # async fn device(nvs: EspDefaultNvsPartition, mqtt: &MqttHandle) {
//! const DEFAULT: Calibration = match Calibration::new(2536, 879) {
//!     Ok(calibration) => calibration,
//!     Err(_) => panic!("the default calibration is not valid"),
//! };
//! // The `const` block makes a wrong name fail the build.
//! let slots = const { CalibrationSlots::new([CalibrationSlot::new("moisture-01", DEFAULT)]) };
//! let store = SettingsStore::open(nvs);
//! store.load(&slots);
//! device_config::config_loop(mqtt, &slots, &store, || log::info!("saved")).await;
//! # }
//! ```

use embassy_time::{Duration, with_timeout};
use esp_idf_svc::{
    nvs::{EspDefaultNvs, EspDefaultNvsPartition},
    sys::EspError,
};
use fak_core::{
    device_config::{CalibrationSlots, DocumentError, Rejected, evaluate, report},
    moisture::Calibration,
};

use crate::{
    diagnostics,
    mqtt::{DesiredMessage, MqttHandle},
    sntp,
};

/// The NVS namespace of the calibrations. Each key is the name of a gauge.
const NAMESPACE: &str = "fak_cal";

/// How often the configuration in use is reported when nothing changes.
///
/// esp-mqtt sends a message again when its acknowledgment takes over 1 s, so an old report can arrive after a newer one.
/// The next report repairs that, and also a failed publish or a broker that lost its data.
const REPORT_INTERVAL: Duration = Duration::from_secs(60);

/// Why a setting couldn't be saved. Its text goes to `config/reported`.
#[derive(Debug, thiserror::Error)]
enum SaveError {
    /// The storage didn't open at boot, so nothing can be saved.
    #[error("the settings storage of the device didn't open at boot")]
    Closed,
    /// NVS refused to write the value.
    #[error("the device couldn't save it: {0}")]
    Write(EspError),
}

/// The settings saved in the flash of the device.
///
/// A device whose storage fails still measures with its built-in values, so a failure here never stops it.
/// `config/reported` shows it: the sensors stay in `defaults`, and each new setting is refused with the reason.
pub struct SettingsStore {
    nvs: Option<EspDefaultNvs>,
}

impl SettingsStore {
    /// Opens the storage in `partition`, which comes from [`boot::nvs`](crate::boot::nvs).
    #[must_use]
    pub fn open(partition: EspDefaultNvsPartition) -> Self {
        let nvs = EspDefaultNvs::new(partition, NAMESPACE, true)
            .inspect_err(|e| log::error!("opening the settings storage: {e}"))
            .ok();
        Self { nvs }
    }

    /// Puts the saved calibration of each sensor in its slot.
    /// A sensor with nothing saved, or with a value that can't be used, keeps the built-in one.
    pub fn load<const N: usize>(&self, slots: &CalibrationSlots<N>) {
        let Some(nvs) = &self.nvs else {
            return;
        };
        for slot in slots.each() {
            let name = slot.name();
            match nvs.get_u32(name) {
                Ok(Some(packed)) => match Calibration::from_u32(packed) {
                    Ok(calibration) => slot.set_saved(calibration),
                    Err(e) => log::warn!("ignoring the saved calibration of {name}: {e}"),
                },
                Ok(None) => log::info!("{name} has no saved calibration"),
                Err(e) => log::warn!("reading the saved calibration of {name}: {e}"),
            }
        }
    }

    fn save(&self, name: &str, calibration: Calibration) -> Result<(), SaveError> {
        let nvs = self.nvs.as_ref().ok_or(SaveError::Closed)?;
        let packed = calibration.to_u32();
        let Err(e) = nvs.set_u32(name, packed) else {
            return Ok(());
        };
        // NVS can write the new value and still fail, when it can't erase the old one.
        // The device would use the new value after a restart, so what counts is what a read returns.
        if matches!(nvs.get_u32(name), Ok(Some(saved)) if saved == packed) {
            log::warn!("saving the calibration of {name} reported an error, but it is saved: {e}");
            return Ok(());
        }
        Err(SaveError::Write(e))
    }
}

/// Applies each `config/desired` and reports the configuration in use: at the start, after each document, and every minute.
/// A new value is saved first and used only if the save worked, so the device never uses one that a restart would lose.
///
/// It calls `on_saved` after each document that saved at least one new value. The call must return quickly, because it holds up every task.
/// A device with nothing to do there passes `|| {}`.
pub async fn config_loop<const N: usize>(
    mqtt: &MqttHandle,
    slots: &CalibrationSlots<N>,
    store: &SettingsStore,
    mut on_saved: impl FnMut(),
) {
    let mut outcome = Ok(Rejected::default());
    loop {
        mqtt.report_config(report(slots, &outcome, sntp::unix_secs()));
        diagnostics::log_memory("main");
        // The timeout only means that it is time to report again.
        if let Ok(message) = with_timeout(REPORT_INTERVAL, mqtt.receive_desired()).await {
            outcome = match message {
                DesiredMessage::Document(payload) => apply(&payload, slots, store, &mut on_saved),
                DesiredMessage::TooBig { bytes } => Err(DocumentError::TooBig { bytes }),
                DesiredMessage::Cleared => Ok(Rejected::default()),
            };
            if let Err(e) = &outcome {
                log::warn!("config/desired refused: {e}");
            }
        }
    }
}

/// Saves and uses the changes that `payload` asks for, and returns the parts that were refused.
/// Calls `on_saved` once if it saved any.
fn apply<const N: usize>(
    payload: &[u8],
    slots: &CalibrationSlots<N>,
    store: &SettingsStore,
    on_saved: &mut impl FnMut(),
) -> Result<Rejected, DocumentError> {
    let evaluation = evaluate(payload, slots)?;
    let mut rejected = evaluation.rejected;
    let mut saved_any = false;
    for change in evaluation.changes {
        let name = change.slot.name();
        match store.save(name, change.calibration) {
            Ok(()) => {
                change.slot.set_saved(change.calibration);
                saved_any = true;
                log::info!("new calibration of {name}: {:?}", change.calibration);
            }
            Err(e) => {
                log::warn!("calibration of {name} refused: {e}");
                rejected.refuse_calibration(name, &e.to_string());
            }
        }
    }
    if saved_any {
        on_saved();
    }
    Ok(rejected)
}

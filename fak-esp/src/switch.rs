//! Outputs that are on or off, such as a pump or a light, and the task that runs their commands.
//!
//! Create each [`GpioSwitch`] early in `main`, so its load is in the safe state before the network is up.
//! Then run [`switch_loop`] as a task.
//!
//! That is not enough by itself: from a reset until `main` runs, the chip doesn't drive the pin, and some pins have a pull-up or are outputs.
//! Give the load an external resistor to its off level, and don't put one that is on at a high level on GPIO2, GPIO6, GPIO9 or GPIO18 to GPIO21.
//! See "GPIO" in the [ESP32-C3 hardware design guidelines](https://docs.espressif.com/projects/esp-hardware-design-guidelines/en/latest/esp32c3/schematic-checklist.html#gpio).
//!
//! **Nothing here limits how long a switch stays on.** Add that limit before connecting a pump.
//!
//! ```no_run
//! # use esp_idf_svc::{hal::gpio::{Gpio7, Level}, sys::EspError};
//! # use fak_core::actionable::{Actionables, Switch, SwitchState};
//! # use fak_esp::{mqtt::MqttHandle, switch::{self, GpioSwitch}};
//! # async fn device(pin: Gpio7<'static>, mqtt: &MqttHandle) -> Result<(), EspError> {
//! const SWITCHES: [Switch; 1] = [Switch { id: "pump", safe_value: SwitchState::Off }];
//! // It goes to `network::Config::actionables`.
//! const ACTIONABLES: Actionables = match Actionables::new(&SWITCHES) {
//!     Some(actionables) => actionables,
//!     None => panic!("an actionable ID is not valid, or is repeated"),
//! };
//! let mut pump = GpioSwitch::new(pin, Level::High, SWITCHES[0].safe_value)?;
//! switch::switch_loop(mqtt, &SWITCHES, [&mut pump]).await;
//! # Ok(())
//! # }
//! ```

use esp_idf_svc::{
    hal::gpio::{Level, Output, OutputPin, PinDriver},
    sys::{EspError, esp, gpio_set_level},
};
use fak_core::actionable::{CommandError, Switch, SwitchState};

use crate::{mqtt::MqttHandle, sntp};

/// Something the device turns on and off.
pub trait SwitchOutput {
    /// Puts the output in `state`.
    ///
    /// # Errors
    ///
    /// Returns the error of the hardware, and then the output keeps its earlier state.
    fn set(&mut self, state: SwitchState) -> Result<(), EspError>;
}

/// A switch on a GPIO pin.
pub struct GpioSwitch<'d> {
    pin: PinDriver<'d, Output>,
    on_level: Level,
}

impl<'d> GpioSwitch<'d> {
    /// Takes `pin` for a load that is on while the pin is at `on_level`, and starts it in `initial`.
    ///
    /// # Errors
    ///
    /// Returns the error of the GPIO driver.
    pub fn new(
        pin: impl OutputPin + 'd,
        on_level: Level,
        initial: SwitchState,
    ) -> Result<Self, EspError> {
        // The level goes first: a pin that becomes an output before it has one would switch the load for a moment.
        // SAFETY: `pin` is owned, so nothing else uses it, and the call only writes its output register.
        esp!(unsafe { gpio_set_level(pin.pin().into(), level(on_level, initial) as u32) })?;
        Ok(Self {
            pin: PinDriver::output(pin)?,
            on_level,
        })
    }
}

impl SwitchOutput for GpioSwitch<'_> {
    fn set(&mut self, state: SwitchState) -> Result<(), EspError> {
        self.pin.set_level(level(self.on_level, state))
    }
}

/// The level that puts a load in `state`, if it is on at `on_level`.
fn level(on_level: Level, state: SwitchState) -> Level {
    match state {
        SwitchState::On => on_level,
        SwitchState::Off => !on_level,
    }
}

/// The switches of a device with their outputs, which go back to their safe values when this is dropped.
///
/// When a task ends, [`tasks::run_until_exit`](crate::tasks::run_until_exit) drops the others, and the device waits for over 10 s before it restarts.
/// A pump must not run meanwhile.
struct SafeOutputs<'m, 'a, const N: usize> {
    mqtt: &'m MqttHandle,
    switches: &'static [Switch; N],
    outputs: [&'a mut dyn SwitchOutput; N],
}

impl<const N: usize> Drop for SafeOutputs<'_, '_, N> {
    fn drop(&mut self) {
        for (switch, output) in self.switches.iter().zip(&mut self.outputs) {
            match output.set(switch.safe_value) {
                // Only the switches the device announced have a state on the broker.
                Ok(()) if self.mqtt.actionables().switches().contains(switch) => {
                    self.mqtt
                        .report_state(switch.id, switch.safe_value, sntp::unix_secs());
                }
                Ok(()) => {}
                Err(e) => log::error!("{} didn't go to its safe value: {e}", switch.id),
            }
        }
    }
}

/// Puts each output in its safe value, and then runs every command that arrives for it.
///
/// `outputs` has one output for each of `switches`, in the same order, and the compiler checks the count.
/// `switches` must be the list that the device gave to `network::Config::actionables`.
///
/// It ends at once if the lists differ or if an output can't go to its safe value, and the device shows `E-86`.
///
/// A switch keeps its state while the broker is down.
/// If the tasks end, for example because WiFi was down for too long, each output goes back to its safe value.
pub async fn switch_loop<const N: usize>(
    mqtt: &MqttHandle,
    switches: &'static [Switch; N],
    outputs: [&mut dyn SwitchOutput; N],
) {
    let mut safe = SafeOutputs {
        mqtt,
        switches,
        outputs,
    };
    if mqtt.actionables().switches() != switches.as_slice() {
        log::error!("switch_loop and network::Config::actionables have different switches");
        return;
    }
    for (switch, output) in switches.iter().zip(&mut safe.outputs) {
        if let Err(e) = output.set(switch.safe_value) {
            log::error!("{} didn't go to its safe value: {e}", switch.id);
            return;
        }
        mqtt.report_state(switch.id, switch.safe_value, sntp::unix_secs());
    }
    loop {
        let command = mqtt.receive_command().await;
        let Some((switch, output)) = switches
            .iter()
            .zip(&mut safe.outputs)
            .find(|(switch, _)| switch.id == command.actionable)
        else {
            log::error!("{} has no output in switch_loop", command.actionable);
            continue;
        };
        let outcome = output
            .set(command.state)
            .map_err(|e| CommandError::Hardware(e.to_string()));
        match &outcome {
            Ok(()) => {
                log::info!("{} is {}", switch.id, command.state.as_str());
                mqtt.report_state(switch.id, command.state, sntp::unix_secs());
            }
            Err(e) => log::warn!("a command for {} didn't run: {e}", switch.id),
        }
        // The state goes first, so whoever reads the answer finds the new state on the broker.
        mqtt.answer(command, &outcome);
    }
}

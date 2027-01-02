//! Reusable firmware code for fak devices built on ESP-IDF (ESP32).
//!
//! The crate holds the parts that every device needs:
//!
//! - [`boot`]: the boot steps every device runs, in order, from its `main`.
//! - [`restart`]: logs why a failure happened and restarts the device, after showing the code and sounding it in Morse with [`restart::fail`].
//! - [`logging`]: installs the logger and sets the level of each module.
//! - [`adc`]: creates the ADC1 driver that analog sensors share.
//! - [`wifi`]: joins a WiFi network and watches the link.
//! - [`sntp`]: syncs the clock with a time server.
//! - [`mqtt`]: connects to a broker, publishes readings and receives commands.
//! - [`device_config`]: applies, saves and reports the settings that arrive over MQTT.
//! - [`metrics`]: reports the health of the device over MQTT.
//! - [`switch`]: runs the commands for the outputs that are on or off.
//! - [`network`]: brings up WiFi, SNTP and MQTT in order.
//! - [`sound`]: plays melodies on a passive buzzer, also while the tasks run.
//! - [`tasks`]: runs the device's tasks side by side until one ends.
//! - [`display`]: the [`Draw`](display::Draw) trait and the display loop.
//! - `display::tm1637`, `moisture` and `buzzer`: the feature-gated modules, see below.
//!
//! A sensor stores its readings in a [`fak_core::gauge::LatestGauge`], which the display loop and [`mqtt::publish_loop`] read.
//!
//! Outside [`boot`], the library never restarts the device.
//! Every function returns an error, and the device's `main` decides what to do, usually [`restart::fail`].
//!
//! Every public error implements [`fak_core::fault::HasFault`], whose `fault()` returns a [`fak_core::fault::Fault`].
//! That is the `E-` code, two hex digits like `E-1B`, that the device shows on its display.
//! The codes are listed in `fak-core/src/fault.rs`.
//!
//! # Features
//!
//! - `tm1637`: the TM1637 4-digit display driver in `display::tm1637`.
//! - `moisture`: the capacitive soil moisture sensor in `moisture`.
//! - `diagnostics`: logs the free memory on the serial port, for development. See [`diagnostics`].
//! - `buzzer`: the active and passive buzzers in `buzzer`, which sound the fault code before a restart.
//!
//! # Using it in a device
//!
//! - The device crate must depend on `fak-esp` directly.
//!   `esp-idf-sys` reads the `espressif/mqtt` component metadata (in `fak-esp/Cargo.toml`) only from the root package and its direct dependencies.
//! - The device crate must also depend on `esp-idf-svc` directly, and call `embuild::espidf::sysenv::output()` in its `build.rs`.
//!   A library's `cargo::rustc-link-arg` lines don't reach the binary.
//! - Only [`boot`] takes the peripheral singletons (`Peripherals`, `EspSystemEventLoop`, `EspDefaultNvsPartition`).
//!   Every other module receives what it needs from the device.
//!
//! # Example
//!
//! The boot sequence of a device, shortened from the `main` of `lector-humedad`.
//!
//! ```no_run
//! # use fak_core::{device_config::CalibrationSlots, fault::TaskFault, actionable::Actionables, gauge::{Gauge, GaugeSpec, LatestGauge}, meta::Identity};
//! # use fak_esp::{
//! #     adc, boot,
//! #     buzzer::PassiveBuzzer,
//! #     device_config::{self, SettingsStore},
//! #     display::{self, tm1637::{Brightness, Tm1637Screen}},
//! #     metrics, mqtt, network, restart, tasks, wifi,
//! # };
//! // Placeholder values. A real device reads them from its own configuration.
//! const NETWORK: network::Config<'static> = network::Config {
//!     wifi: wifi::Credentials { ssid: "my-network", password: "a-long-passphrase" },
//!     sntp_server: "pool.ntp.org",
//!     broker: mqtt::Broker { host: "192.168.1.10", port: 1883, password: "broker-password" },
//!     // `None` keeps the driver default. See `fak_core::tx_power::TxPower`.
//!     wifi_max_tx_power: None,
//!     // A device that lists actionables runs their commands with `switch::switch_loop`, in a task of its own.
//!     actionables: Actionables::NONE,
//!     identity: Identity {
//!         device_type: env!("CARGO_PKG_NAME"),
//!         model: "esp32-c3",
//!         firmware_version: env!("CARGO_PKG_VERSION"),
//!         zone: None,
//!     },
//! };
//!
//! fn main() {
//!     let peripherals = boot::start(&["my_device"]);
//!     // The buzzer goes before the display, so a display failure still sounds its code.
//!     let mut buzzer = PassiveBuzzer::new(
//!         peripherals.ledc.timer0,
//!         peripherals.ledc.channel0,
//!         peripherals.pins.gpio10,
//!         2048,
//!     )
//!     .unwrap_or_else(|e| restart::fail_early(e));
//!     let mut screen = boot::screen(
//!         &mut buzzer,
//!         Tm1637Screen::new(peripherals.pins.gpio5, peripherals.pins.gpio6, Brightness::L5),
//!     );
//!
//!     // The display is up, so from here on every failure shows and sounds its code before the restart.
//!     // `setup` leaks the `Network`, so WiFi, SNTP and MQTT stay up for as long as the device runs.
//!     let nvs = boot::nvs(&mut screen, &mut buzzer);
//!     let settings = SettingsStore::open(nvs.clone());
//!     let network = boot::network(&mut screen, &mut buzzer, &NETWORK, peripherals.modem, nvs);
//!     let _adc1 = adc::adc1(peripherals.adc1)
//!         .unwrap_or_else(|e| restart::fail(&mut screen, &mut buzzer, e));
//!
//!     // A sensor task stores its readings here; see `moisture::MoistureSensor::run`.
//!     let gauge = LatestGauge::new(const { GaugeSpec::new("moisture-01", "%").with_range(0, 100) });
//!     let gauges: [&dyn Gauge; 1] = [&gauge];
//!     let interval = mqtt::PublishInterval::from_secs(60)
//!         .expect("the interval is above zero");
//!     // No sensor of this example takes a calibration, so the list of slots is empty.
//!     let calibrations = CalibrationSlots::new([]);
//!     let exit = tasks::run_until_exit([
//!         tasks::forever(TaskFault::Display, display::display_loop(&gauge, &mut screen)),
//!         tasks::forever(TaskFault::Publish, mqtt::publish_loop(&gauges, &network.mqtt, interval)),
//!         tasks::forever(TaskFault::Config, device_config::config_loop(&network.mqtt, &calibrations, &settings, || {})),
//!         tasks::forever(TaskFault::Metrics, metrics::metrics_loop(&network.mqtt)),
//!         tasks::until_error(wifi::monitor(&mut network.wifi, |_| {})),
//!     ]);
//!     restart::fail(&mut screen, &mut buzzer, exit);
//! }
//! ```
pub mod adc;
pub mod boot;
#[cfg(feature = "buzzer")]
pub mod buzzer;
pub mod device_config;
pub mod diagnostics;
pub mod display;
pub mod logging;
pub mod metrics;
#[cfg(feature = "moisture")]
pub mod moisture;
pub mod mqtt;
pub mod network;
pub mod restart;
pub mod sntp;
pub mod sound;
pub mod switch;
pub mod tasks;
pub mod wifi;

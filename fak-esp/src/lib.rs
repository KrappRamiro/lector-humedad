//! Reusable firmware code for fak devices built on ESP-IDF (ESP32).
//!
//! The crate holds the parts that every device needs:
//!
//! - [`restart`]: logs why a failure happened and restarts the device, after showing the code and sounding it in Morse with [`restart::fail`].
//! - [`logging`]: installs the logger and sets the level of each module.
//! - [`adc`]: creates the ADC1 driver that analog sensors share.
//! - [`wifi`]: joins a WiFi network and watches the link.
//! - [`sntp`]: syncs the clock with a time server.
//! - [`mqtt`]: connects to a broker, publishes readings and receives commands.
//! - [`network`]: brings up WiFi, SNTP and MQTT in order.
//! - [`tasks`]: runs the device's tasks side by side until one ends.
//! - [`display`]: the [`Draw`](display::Draw) trait and the display loop.
//! - `display::tm1637`, `moisture` and `buzzer`: the feature-gated modules, see below.
//!
//! A sensor stores its readings in a [`fak_core::gauge::LatestGauge`], which the display loop and [`mqtt::publish_loop`] read.
//!
//! The library never restarts the device.
//! Every function returns an error, and the device's `main` decides what to do, usually [`restart::fail_on`].
//!
//! Every public error implements [`fak_core::fault::HasFault`], whose `fault()` returns a [`fak_core::fault::Fault`].
//! That is the `E-` code, two hex digits like `E-1B`, that the device shows on its display.
//! The codes are listed in `fak-core/src/fault.rs`.
//!
//! # Features
//!
//! - `tm1637`: the TM1637 4-digit display driver in `display::tm1637`.
//! - `moisture`: the capacitive soil moisture sensor in `moisture`.
//! - `buzzer`: the active and passive buzzers in `buzzer`, which sound the fault code before a restart.
//!
//! # Using it in a device
//!
//! - The device crate must depend on `fak-esp` directly.
//!   `esp-idf-sys` reads the `espressif/mqtt` component metadata (in `fak-esp/Cargo.toml`) only from the root package and its direct dependencies.
//! - The device crate must also depend on `esp-idf-svc` directly, and call `embuild::espidf::sysenv::output()` in its `build.rs`.
//!   A library's `cargo::rustc-link-arg` lines don't reach the binary.
//! - The library never takes a peripheral singleton (`Peripherals`, `EspSystemEventLoop`, `EspDefaultNvsPartition`).
//!   The device takes them and passes them in.
//!
//! # Example
//!
//! The boot sequence of a device, shortened from the `main` of `lector-humedad`.
//!
//! ```no_run
//! # use esp_idf_svc::{
//! #     eventloop::EspSystemEventLoop,
//! #     hal::{peripherals::Peripherals, task::block_on},
//! #     nvs::EspDefaultNvsPartition,
//! # };
//! # use fak_core::{
//! #     fault::{BootFault, Fault},
//! #     gauge::{Gauge, LatestGauge},
//! #     readout::Readout,
//! # };
//! # use fak_esp::{
//! #     adc,
//! #     buzzer::PassiveBuzzer,
//! #     display::{
//! #         self,
//! #         tm1637::{Brightness, Tm1637Screen},
//! #     },
//! #     logging, mqtt, network, restart, wifi,
//! # };
//! // Placeholder values. A real device reads them from its own configuration.
//! const NETWORK: network::Config<'static> = network::Config {
//!     wifi: wifi::Credentials { ssid: "my-network", password: "a-long-passphrase" },
//!     sntp_server: "pool.ntp.org",
//!     broker: mqtt::Broker { host: "192.168.1.10", port: 1883, password: "broker-password" },
//!     // `None` keeps the driver default. See `fak_core::tx_power::TxPower`.
//!     wifi_max_tx_power: None,
//!     // Received on `fak/v1/devices/{device_id}/commands/ping`.
//!     commands: &["ping"],
//! };
//!
//! fn main() {
//!     esp_idf_svc::sys::link_patches();
//!     logging::install();
//!
//!     let peripherals = Peripherals::take()
//!         .unwrap_or_else(|e| {
//!             restart::fail_early(Fault::Boot(BootFault::Peripherals), &anyhow::Error::new(e).context("taking the peripherals"))
//!         });
//!     // The buzzer goes before the display, so a display failure still sounds its code.
//!     let mut buzzer = PassiveBuzzer::new(
//!         peripherals.ledc.timer0,
//!         peripherals.ledc.channel0,
//!         peripherals.pins.gpio10,
//!     )
//!     .unwrap_or_else(|e| restart::fail_early_on(e));
//!     let mut screen = block_on(Tm1637Screen::new(
//!         peripherals.pins.gpio5,
//!         peripherals.pins.gpio6,
//!         Brightness::L5,
//!     ))
//!     .unwrap_or_else(|e| restart::fail_sounding_on(&mut buzzer, e));
//!     display::show_blocking(&mut screen, Readout::NoReading);
//!
//!     // The display is up, so from here on every failure shows and sounds its code before the restart.
//!     // An `EspError` has no code of its own, so the device passes one, and a context message for the log.
//!     let sysloop = EspSystemEventLoop::take()
//!         .unwrap_or_else(|e| {
//!             let reason = anyhow::Error::new(e).context("taking the system event loop");
//!             restart::fail(&mut screen, &mut buzzer, Fault::Boot(BootFault::EventLoop), &reason)
//!         });
//!     let nvs = EspDefaultNvsPartition::take()
//!         .unwrap_or_else(|e| {
//!             let reason = anyhow::Error::new(e).context("taking the default NVS partition");
//!             restart::fail(&mut screen, &mut buzzer, Fault::Boot(BootFault::Nvs), &reason)
//!         });
//!     // `setup` leaks the `Network`, so WiFi, SNTP and MQTT stay up for as long as the device runs.
//!     let network = network::setup(&NETWORK, peripherals.modem, sysloop, Some(nvs))
//!         .unwrap_or_else(|e| restart::fail_on(&mut screen, &mut buzzer, e));
//!     let _adc1 = adc::adc1(peripherals.adc1)
//!         .unwrap_or_else(|e| restart::fail_on(&mut screen, &mut buzzer, e));
//!
//!     // A sensor task stores its readings here; see `moisture::MoistureSensor::run`.
//!     let gauge = LatestGauge::new("moisture-01");
//!     let gauges: [&dyn Gauge; 1] = [&gauge];
//!     block_on(async {
//!         let interval = mqtt::PublishInterval::new(embassy_time::Duration::from_secs(60))
//!             .expect("the interval is above zero");
//!         let publish = mqtt::publish_loop(&gauges, &network.mqtt, interval);
//!         let commands = async {
//!             loop {
//!                 let command = network.mqtt.receive_command().await;
//!                 log::info!("received {}", command.name);
//!             }
//!         };
//!         embassy_futures::select::select(publish, commands).await;
//!     });
//! }
//! ```
pub mod adc;
#[cfg(feature = "buzzer")]
pub mod buzzer;
pub mod display;
pub mod logging;
#[cfg(feature = "moisture")]
pub mod moisture;
pub mod mqtt;
pub mod network;
pub mod restart;
pub mod sntp;
pub mod tasks;
pub mod wifi;

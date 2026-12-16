//! Reusable firmware code for fak devices built on ESP-IDF (ESP32).
//!
//! The crate holds the parts that every device needs:
//!
//! - [`restart`]: logs why a failure happened and restarts the device.
//! - [`logging`]: installs the logger and sets the level of each module.
//! - [`wifi`]: joins a WiFi network and watches the link.
//! - [`sntp`]: syncs the clock with a time server.
//! - [`mqtt`]: connects to a broker, publishes readings and receives commands.
//! - [`network`]: brings up WiFi, SNTP and MQTT in order.
//! - [`display`]: the [`Draw`](display::Draw) trait and the display loop.
//! - `display::tm1637` and `moisture`: the two feature-gated modules, see below.
//!
//! The library never restarts the device.
//! Every function returns an error, and the device's `main` decides what to do, usually [`restart::fail_and_restart`].
//!
//! Every public error has a `fault()` method that returns a [`fak_core::fault::Fault`].
//! That is the `E-NN` code the device shows on its display.
//! The codes are listed in `fak-core/src/fault.rs`.
//!
//! # Features
//!
//! - `tm1637`: the TM1637 4-digit display driver in `display::tm1637`.
//! - `moisture`: the capacitive soil moisture sensor in `moisture`.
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
//! # use fak_core::readout::Readout;
//! # use fak_esp::{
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
//! };
//!
//! fn main() {
//!     esp_idf_svc::sys::link_patches();
//!     logging::install();
//!
//!     let peripherals = Peripherals::take()
//!         .unwrap_or_else(|e| restart::fail_and_restart(&e));
//!     let mut screen = block_on(Tm1637Screen::new(
//!         peripherals.pins.gpio5,
//!         peripherals.pins.gpio6,
//!         Brightness::L5,
//!     ))
//!     .unwrap_or_else(|e| restart::fail_and_restart(&e));
//!     display::show_blocking(&mut screen, Readout::NoReading);
//!
//!     let sysloop = EspSystemEventLoop::take()
//!         .unwrap_or_else(|e| restart::fail_and_restart(&e));
//!     let nvs = EspDefaultNvsPartition::take()
//!         .unwrap_or_else(|e| restart::fail_and_restart(&e));
//!     // It holds the WiFi driver, the SNTP client and the MQTT handle, so it must live as long as the device.
//!     // The display is up, so the failure shows its code before the restart.
//!     let _network = network::setup(&NETWORK, peripherals.modem, sysloop, Some(nvs))
//!         .unwrap_or_else(|e| {
//!             display::show_blocking(&mut screen, Readout::Fault(e.fault()));
//!             restart::fail_and_restart(&e)
//!         });
//! }
//! ```
pub mod adc;
pub mod display;
pub mod logging;
#[cfg(feature = "moisture")]
pub mod moisture;
pub mod mqtt;
pub mod network;
pub mod restart;
pub mod sntp;
pub mod wifi;

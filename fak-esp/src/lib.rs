//! Código reutilizable para los ESP32 con esp-idf
//! Tiene WiFi, SNTP, MQTT y todo el interfaseo con el hardware
//!
//! # Features
//!
//! - `tm1637`: the TM1637 4-digit display driver in `display::tm1637`.
//! - `moisture`: the capacitive soil moisture sensor in `moisture`.
pub mod display;
pub mod logging;
#[cfg(feature = "moisture")]
pub mod moisture;
pub mod mqtt;
pub mod network;
pub mod restart;
pub mod sntp;
pub mod wifi;

//! Código reutilizable para los ESP32 con esp-idf
//! Tiene WiFi, SNTP, MQTT y todo el interfaseo con el hardware
pub mod logging;
pub mod mqtt;
pub mod network;
pub mod restart;
pub mod sntp;
pub mod wifi;

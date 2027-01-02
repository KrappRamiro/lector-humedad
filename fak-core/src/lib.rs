//! The logic of the firmware that doesn't touch hardware, so it can be tested on the PC.
#![forbid(unsafe_code)]
pub mod cfg;
pub mod device_config;
pub mod fault;
pub mod gauge;
pub mod host;
pub mod melody;
pub mod moisture;
pub mod morse;
pub mod payload;
pub mod readout;
pub mod topics;
pub mod tx_power;
pub mod wifi_link;

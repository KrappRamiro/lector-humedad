//! The logic of the firmware that doesn't touch hardware, so it can be tested on the PC.
#![forbid(unsafe_code)]
pub mod actionable;
pub mod cfg;
pub mod device_config;
pub mod fault;
pub mod gauge;
pub mod host;
pub mod interval;
pub mod melody;
pub mod meta;
pub mod moisture;
pub mod morse;
pub mod newest;
pub mod payload;
pub mod readout;
pub mod topics;
pub mod tx_power;
pub mod wifi_link;

/// Whether two names are equal. `==` on strings doesn't work in a `const fn`.
const fn same_name(left: &str, right: &str) -> bool {
    let (mut left, mut right) = (left.as_bytes(), right.as_bytes());
    while let ([left_byte, left_rest @ ..], [right_byte, right_rest @ ..]) = (left, right) {
        if *left_byte != *right_byte {
            return false;
        }
        left = left_rest;
        right = right_rest;
    }
    left.is_empty() && right.is_empty()
}

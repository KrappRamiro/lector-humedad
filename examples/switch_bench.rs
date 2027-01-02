//! Bench firmware that tests the commands of a switch on the board of `lector-humedad`.
//!
//! The switch is the blue LED of an ESP32-C3 Super Mini, on GPIO8, which is on while the pin is low.
//! Flash it with `cargo run --release --example switch_bench`, and send commands to `actionables/led/command`.
//!
//! It uses the same device ID as the real firmware, because the ID is the MAC address.
//! So afterwards, flash the real firmware and delete the retained `actionables/led/state`.

#[path = "../src/config.rs"]
mod config;

use esp_idf_svc::hal::gpio::Level;
use fak_core::{
    actionable::{Actionables, Switch, SwitchState},
    device_config::CalibrationSlots,
    fault::{DeviceFault, Fault, TaskFault},
    meta::Identity,
    morse::NoBeeper,
    tx_power::TxPower,
};
use fak_esp::{
    boot,
    device_config::{self, SettingsStore},
    display::tm1637::{Brightness, Tm1637Screen},
    metrics, mqtt, network, restart,
    switch::{self, GpioSwitch},
    tasks, wifi,
};

const SWITCHES: [Switch; 1] = [Switch {
    id: "led",
    safe_value: SwitchState::Off,
}];

const ACTIONABLES: Actionables = match Actionables::new(&SWITCHES) {
    Some(actionables) => actionables,
    None => panic!("an actionable ID is not valid, or is repeated"),
};

const PUBLISH_INTERVAL: mqtt::PublishInterval = match mqtt::PublishInterval::from_secs(60) {
    Some(interval) => interval,
    None => panic!("PUBLISH_INTERVAL must be above zero"),
};

/// The pin of the LED couldn't be set up.
const LED_FAULT: DeviceFault = match DeviceFault::new(0xF0) {
    Ok(fault) => fault,
    Err(_) => panic!("a device code must be 0xF0 to 0xFF"),
};

/// The same limit as the real firmware, because it is the same board.
const WIFI_MAX_TX_POWER: TxPower = match TxPower::new(30) {
    Ok(power) => power,
    Err(_) => panic!("WIFI_MAX_TX_POWER must be 8 to 84"),
};

const NETWORK: network::Config<'static> = network::Config {
    wifi: wifi::Credentials {
        ssid: config::WIFI_SSID,
        password: config::WIFI_PASSWORD,
    },
    sntp_server: config::SNTP_SERVER,
    broker: mqtt::Broker {
        host: config::MQTT_HOST,
        port: config::MQTT_PORT,
        password: config::MQTT_PASSWORD,
    },
    wifi_max_tx_power: Some(WIFI_MAX_TX_POWER),
    actionables: ACTIONABLES,
    identity: Identity {
        device_type: "switch-bench",
        model: "esp32-c3",
        firmware_version: config::FIRMWARE_VERSION,
        zone: config::ZONE,
    },
};

fn main() {
    let peripherals = boot::start(&["switch_bench"]);
    // The switch goes first, so its load is off while the network comes up.
    let led = GpioSwitch::new(peripherals.pins.gpio8, Level::Low, SWITCHES[0].safe_value);

    // The bench has no buzzer. The display shows the code of a failure.
    let mut buzzer = NoBeeper;
    let mut screen = boot::screen(
        &mut buzzer,
        Tm1637Screen::new(
            peripherals.pins.gpio5,
            peripherals.pins.gpio6,
            Brightness::L5,
        ),
    );
    let mut led = led.unwrap_or_else(|e| {
        restart::fail_with_code(&mut screen, &mut buzzer, Fault::Device(LED_FAULT), &e)
    });
    let nvs = boot::nvs(&mut screen, &mut buzzer);
    let settings = SettingsStore::open(nvs.clone());
    let network = boot::network(&mut screen, &mut buzzer, &NETWORK, peripherals.modem, nvs);
    let calibrations = CalibrationSlots::new([]);

    log::info!("switch bench ready");
    let exit = tasks::run_until_exit([
        tasks::forever(
            TaskFault::Switch,
            switch::switch_loop(&network.mqtt, &SWITCHES, [&mut led]),
        ),
        tasks::forever(
            TaskFault::Publish,
            mqtt::publish_loop(&[], &network.mqtt, PUBLISH_INTERVAL),
        ),
        tasks::forever(
            TaskFault::Config,
            device_config::config_loop(&network.mqtt, &calibrations, &settings, || {}),
        ),
        tasks::forever(TaskFault::Metrics, metrics::metrics_loop(&network.mqtt)),
        tasks::until_error(wifi::monitor(&mut network.wifi, |_| {})),
    ]);
    restart::fail(&mut screen, &mut buzzer, exit);
}

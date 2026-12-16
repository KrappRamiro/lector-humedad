//! Firmware for the moisture reader: reads the sensor, shows the value on the
//! display and publishes it over MQTT.

mod config;
mod display;
mod moisture_sensor;

use crate::{
    display::{Draw, TM1637Screen},
    moisture_sensor::{MoistureGauge, MoistureSensor},
};
use anyhow::Context as _;
use embassy_futures::select::select_array;
use embassy_time::Duration;
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    hal::{adc::oneshot::AdcDriver, gpio::PinDriver, peripherals::Peripherals, task::block_on},
    nvs::EspDefaultNvsPartition,
    wifi::EspWifi,
};
use fak_core::{
    fault::{BootFault, Fault},
    gauge::Gauge,
    moisture::Calibration,
    readout::Readout,
};
use fak_esp::{logging, mqtt, network, restart, wifi};
use std::{convert::Infallible, pin::Pin};
use tm1637_embedded_hal::{Brightness, TM1637Builder};

// TODO: This calibration should instead be capable of being modified on runtime via MQTT, and not a const
const MOISTURE_SENSOR_01_CALIBRATION: Calibration = match Calibration::new(2309, 780) {
    Ok(calibration) => calibration,
    Err(_) => panic!("Moisture sensor 01: dry reading must be above wet reading"),
};

const TASK_NAMES: [&str; 4] = ["moisture_sensor", "display", "MQTT publish", "WiFi monitor"];

/// Modules of this binary that print Debug-level logs.
/// Everything else prints only warnings and errors (`CONFIG_LOG_DEFAULT_LEVEL_WARN` in
/// `sdkconfig.defaults`), so a new module has to be added here to show its `info` and `debug` logs.
/// ESP-IDF matches tags exactly, so `lector_humedad` does not cover submodules.
const DEBUG_TARGETS: &[&str] = &[
    "lector_humedad",
    "lector_humedad::display",
    //"lector_humedad::moisture_sensor",
];

/// Where the device connects: WiFi, the time server and the MQTT broker, from `cfg.toml`.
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
};

/// Draws `readout` outside the task array.
/// Used for error messages on setup.
fn show_on_display(screen: &mut TM1637Screen, readout: Readout<i16>) {
    if let Err(e) = block_on(screen.show(readout)) {
        log::warn!("Display write failed: {e:?}");
    }
}

/// Runs the WiFi monitor, and restarts the device if the link stays down too long.
async fn wifi_task(wifi: &mut EspWifi<'static>) {
    let Err(e) = wifi::monitor(wifi).await;
    restart::fail_and_restart(&anyhow::Error::new(e));
}

fn run() -> anyhow::Result<Infallible> {
    logging::install();
    logging::set_debug_targets(logging::MODULES.iter().chain(DEBUG_TARGETS).copied())
        .context("setting debug log targets")?;

    log::info!("Welcome to lector humedad!");
    log::info!("MQTT host: {}", config::MQTT_HOST);
    log::info!("WiFi SSID: {}", config::WIFI_SSID);

    // Peripherals::take() , using a singleton, makes sure you dont try to interact with a pin in two different pieces of code
    let peripherals = Peripherals::take().context("taking hold of peripherals")?;

    let tm1637_clk = PinDriver::output(peripherals.pins.gpio5)
        .context("setting GPIO5 as output for TM1637 CLK")?;
    let tm1637_dio = PinDriver::output(peripherals.pins.gpio6)
        .context("setting GPIO6 as output for TM1637 DIO")?;
    // ::<4> is for 4-digit displays
    let tm1637 = TM1637Builder::new(tm1637_clk, tm1637_dio, embassy_time::Delay)
        .brightness(Brightness::L5)
        .build_async::<4>();

    // show _something_ on the screen.
    let mut screen = block_on(TM1637Screen::init(tm1637))
        .map_err(|e| anyhow::anyhow!("{e:?}"))
        .context("creating the TM1637 screen")?;

    show_on_display(&mut screen, Readout::NoReading);

    let sysloop = EspSystemEventLoop::take().context("taking the system event loop")?;
    // NVS holds the RF calibration data that the WiFi driver reads.
    let nvs = match EspDefaultNvsPartition::take() {
        Ok(nvs) => nvs,
        Err(e) => {
            let fault = Fault::Boot(BootFault::Nvs);
            show_on_display(&mut screen, Readout::Fault(fault));
            restart::fail_and_restart(
                &anyhow::Error::new(e)
                    .context("taking the default NVS partition")
                    .context(format!("setup failed with code {fault}")),
            );
        }
    };
    // NEVER DROP `network` !!!
    // It holds the WiFi driver, the SNTP client and the MQTT handle
    let mut network = match network::setup(&NETWORK, peripherals.modem, sysloop, Some(nvs)) {
        Ok(network) => network,
        Err(e) => {
            let fault = e.fault();
            show_on_display(&mut screen, Readout::Fault(fault));
            restart::fail_and_restart(
                &anyhow::Error::new(e).context(format!("setup failed with code {fault}")),
            );
        }
    };

    // AdcDriver owns the ADC.
    // there's just one usable unit on the ESP32 C3: adc1. It is used regardless of which GPIO between 0 and 4 is used
    // adc2 does exist, but its usage its not recommended,
    // see https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32c3/03-errata-description/index.html
    let adc1 = AdcDriver::new(peripherals.adc1).context("creating the ADC1 driver")?;

    // When choosing pins, remember:
    // - GPIO 0-4   --> ADC pins
    // - GPIO 9     --> Strapping pin (BOOT) (TRY TO AVOID, see links)
    // - GPIO 2,8   --> Strapping pin (BOOT) (TRY TO AVOID, see links)
    // - GPIO 20/21 --> UART RX/TX pins
    // See https://www.espboards.dev/blog/esp32-strapping-pins/
    // See https://esp32.com/viewtopic.php?p=83835

    let moisture_gauge = MoistureGauge::new("moisture-01");
    let mut moisture_sensor = MoistureSensor::new(
        MOISTURE_SENSOR_01_CALIBRATION,
        peripherals.pins.gpio0,
        &adc1,
        Duration::from_millis(100),
    )
    .context("creating the moisture sensor")?;
    let gauges: [&dyn Gauge; 1] = [&moisture_gauge];

    // The tasks never end. If one does, it's a bug.
    // If you add more tasks, please modify TASK_NAMES too
    let tasks: [Pin<Box<dyn Future<Output = ()> + '_>>; 4] = [
        Box::pin(moisture_sensor.run(&moisture_gauge)),
        Box::pin(display::display_loop(&moisture_gauge, &mut screen)),
        Box::pin(mqtt::publish_loop(&gauges, &network.mqtt)),
        Box::pin(wifi_task(&mut network.wifi)),
    ];
    let ((), index) = block_on(select_array(tasks));

    // Normally, the code just loops, and nothing reaches beyond here.
    // --- //
    Err(anyhow::anyhow!(
        "the {} task ended, but tasks run forever",
        TASK_NAMES[index]
    ))
}

fn main() {
    // It is necessary to call this function once. Otherwise, some patches to the runtime
    // implemented by esp-idf-sys might not link properly. See https://github.com/esp-rs/esp-idf-template/issues/71
    esp_idf_svc::sys::link_patches();
    match run() {
        Err(e) => restart::fail_and_restart(&e),
        // Because run() its Infallible, match does not ask for Ok(). Pretty neat huh
    }
}

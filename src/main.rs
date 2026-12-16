//! Firmware for the moisture reader: reads the sensor, shows the value on the
//! display and publishes it over MQTT.

mod config;

use embassy_futures::select::select_array;
use embassy_time::Duration;
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    hal::{adc::oneshot::AdcDriver, peripherals::Peripherals, task::block_on},
    nvs::EspDefaultNvsPartition,
    wifi::EspWifi,
};
use fak_core::{
    fault::{BootFault, Fault, HardwareFault, TaskFault},
    gauge::Gauge,
    moisture::Calibration,
    readout::Readout,
};
use fak_esp::{
    display::{
        self,
        tm1637::{Brightness, Tm1637Screen},
    },
    logging,
    moisture::{MoistureGauge, MoistureSensor},
    mqtt, network, restart, wifi,
};
use std::pin::Pin;

// TODO: This calibration should instead be capable of being modified on runtime via MQTT, and not a const
const MOISTURE_SENSOR_01_CALIBRATION: Calibration = match Calibration::new(2309, 780) {
    Ok(calibration) => calibration,
    Err(_) => panic!("Moisture sensor 01: dry reading must be above wet reading"),
};

/// Modules of this binary that print Debug-level logs.
/// Everything else prints only warnings and errors (`CONFIG_LOG_DEFAULT_LEVEL_WARN` in
/// `sdkconfig.defaults`), so a new module has to be added here to show its `info` and `debug` logs.
/// ESP-IDF matches tags exactly, so `lector_humedad` does not cover submodules.
const DEBUG_TARGETS: &[&str] = &[
    "lector_humedad",
    //"fak_esp::moisture",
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

/// Why a task stopped.
/// Tasks run forever, so ending is a fault.
struct TaskExit {
    fault: Fault,
    reason: anyhow::Error,
}

/// The exit of a task that should never end.
fn ended(fault: TaskFault) -> TaskExit {
    TaskExit {
        fault: Fault::Task(fault),
        reason: anyhow::anyhow!("a task that runs forever ended"),
    }
}

/// Before the display is up: logs the code and restarts.
fn fail_early(fault: Fault, reason: anyhow::Error) -> ! {
    restart::fail_and_restart(&reason.context(format!("failed with code {fault}")));
}

/// After the display is up: shows the code, logs it, and restarts.
fn fail(screen: &mut Tm1637Screen, fault: Fault, reason: anyhow::Error) -> ! {
    display::show_blocking(screen, Readout::Fault(fault));
    restart::fail_and_restart(&reason.context(format!("failed with code {fault}")));
}

/// Runs the WiFi monitor.
/// It ends only when the link stays down too long, and `main` then restarts the device.
async fn wifi_task(wifi: &mut EspWifi<'static>) -> TaskExit {
    let Err(e) = wifi::monitor(wifi).await;
    TaskExit {
        fault: e.fault(),
        reason: e.into(),
    }
}

fn main() {
    // It is necessary to call this function once. Otherwise, some patches to the runtime
    // implemented by esp-idf-sys might not link properly. See https://github.com/esp-rs/esp-idf-template/issues/71
    esp_idf_svc::sys::link_patches();
    // It can't fail, so it goes first and every later failure is logged.
    logging::install();

    // Peripherals::take() , using a singleton, makes sure you dont try to interact with a pin in two different pieces of code
    // The display needs its pins from here, so this failure can only be logged.
    let peripherals = Peripherals::take().unwrap_or_else(|e| {
        fail_early(
            Fault::Boot(BootFault::Peripherals),
            anyhow::Error::new(e).context("taking the peripherals"),
        )
    });

    // Set up the display as early as possible, so later failures can show their code.
    let mut screen = block_on(Tm1637Screen::new(
        peripherals.pins.gpio5,
        peripherals.pins.gpio6,
        Brightness::L5,
    ))
    .unwrap_or_else(|e| fail_early(e.fault(), e.into()));
    display::show_blocking(&mut screen, Readout::NoReading);

    // From here on, every failure shows its code.
    if let Err(e) =
        logging::set_debug_targets(logging::MODULES.iter().chain(DEBUG_TARGETS).copied())
    {
        fail(&mut screen, e.fault(), e.into());
    }

    log::info!("Welcome to lector humedad!");
    log::info!("MQTT host: {}", config::MQTT_HOST);
    log::info!("WiFi SSID: {}", config::WIFI_SSID);

    let sysloop = EspSystemEventLoop::take().unwrap_or_else(|e| {
        fail(
            &mut screen,
            Fault::Boot(BootFault::EventLoop),
            anyhow::Error::new(e).context("taking the system event loop"),
        )
    });
    // NVS holds the RF calibration data that the WiFi driver reads.
    let nvs = EspDefaultNvsPartition::take().unwrap_or_else(|e| {
        fail(
            &mut screen,
            Fault::Boot(BootFault::Nvs),
            anyhow::Error::new(e).context("taking the default NVS partition"),
        )
    });
    // NEVER DROP `network` !!!
    // It holds the WiFi driver, the SNTP client and the MQTT handle
    let mut network = network::setup(&NETWORK, peripherals.modem, sysloop, Some(nvs))
        .unwrap_or_else(|e| fail(&mut screen, e.fault(), e.into()));

    // AdcDriver owns the ADC.
    // there's just one usable unit on the ESP32 C3: adc1. It is used regardless of which GPIO between 0 and 4 is used
    // adc2 does exist, but its usage its not recommended,
    // see https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32c3/03-errata-description/index.html
    let adc1 = AdcDriver::new(peripherals.adc1).unwrap_or_else(|e| {
        fail(
            &mut screen,
            Fault::Hardware(HardwareFault::Adc1),
            anyhow::Error::new(e).context("creating the ADC1 driver"),
        )
    });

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
    .unwrap_or_else(|e| fail(&mut screen, e.fault(), e.into()));
    let gauges: [&dyn Gauge; 1] = [&moisture_gauge];

    // The tasks never end. If one does, it's a bug, or the WiFi link stayed down too long.
    // Each task's exit carries its own code.
    let exit = {
        let tasks: [Pin<Box<dyn Future<Output = TaskExit> + '_>>; 4] = [
            Box::pin(async {
                moisture_sensor.run(&moisture_gauge).await;
                ended(TaskFault::Sensor)
            }),
            Box::pin(async {
                display::display_loop(&moisture_gauge, &mut screen).await;
                ended(TaskFault::Display)
            }),
            Box::pin(async {
                mqtt::publish_loop(&gauges, &network.mqtt).await;
                ended(TaskFault::Publish)
            }),
            Box::pin(wifi_task(&mut network.wifi)),
        ];
        block_on(select_array(tasks)).0
    };

    // Normally, the code just loops, and nothing reaches beyond here.
    // --- //
    // The tasks were dropped at the end of the block above, so `screen` is free again.
    fail(&mut screen, exit.fault, exit.reason);
}

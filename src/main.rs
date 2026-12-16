//! Firmware for the moisture reader: reads the sensor, shows the value on the
//! display and publishes it over MQTT.

mod config;

use embassy_futures::select::select_array;
use embassy_time::Duration;
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    hal::{peripherals::Peripherals, task::block_on},
    nvs::EspDefaultNvsPartition,
    wifi::EspWifi,
};
use fak_core::{
    fault::{BootFault, Fault, TaskFault},
    gauge::{Gauge, LatestGauge},
    moisture::Calibration,
    readout::Readout,
};
use fak_esp::{
    adc,
    buzzer::PassiveBuzzer,
    display::{
        self,
        tm1637::{Brightness, Tm1637Screen},
    },
    logging,
    moisture::MoistureSensor,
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

/// How often the latest readings are published.
const PUBLISH_INTERVAL: Duration = Duration::from_secs(60);
// A zero interval makes the ticker fire on every poll and floods the readings queue.
const _: () = assert!(
    PUBLISH_INTERVAL.as_ticks() > 0,
    "PUBLISH_INTERVAL must be above zero"
);

/// Maximum WiFi transmit power, in units of 0.25 dBm.
/// The driver rounds it down to a supported step: 30 falls in `[28, 33]`, which gives 28, so 7 dBm
/// (`esp_wifi.h` in ESP-IDF v6.1).
/// Some ESP32-C3 Super Mini boards have a bad antenna design and can't connect at full power.
/// See <https://forum.arduino.cc/t/no-wifi-connect-with-esp32-c3-super-mini/1324046/24>
const WIFI_MAX_TX_POWER: i8 = 30;
// `esp_wifi_set_max_tx_power` rejects values outside 8 to 84, which would fail with E-16 on every boot.
const _: () = assert!(
    WIFI_MAX_TX_POWER >= 8 && WIFI_MAX_TX_POWER <= 84,
    "WIFI_MAX_TX_POWER must be 8 to 84"
);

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
    wifi_max_tx_power: Some(WIFI_MAX_TX_POWER),
    // lector-humedad has no commands yet.
    commands: &[],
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
        restart::fail_early(
            Fault::Boot(BootFault::Peripherals),
            &anyhow::Error::new(e).context("taking the peripherals"),
        )
    });

    // The buzzer goes first, so a display failure, which can't show its code, still sounds it.
    // A buzzer failure can only be logged.
    // This board has a passive buzzer on GPIO10.
    // For an active buzzer, comment out the `PassiveBuzzer` line and uncomment the `ActiveBuzzer` one.
    let buzzer = PassiveBuzzer::new(
        peripherals.ledc.timer0,
        peripherals.ledc.channel0,
        peripherals.pins.gpio10,
    );
    // let buzzer = fak_esp::buzzer::ActiveBuzzer::new(peripherals.pins.gpio10);
    let mut buzzer =
        buzzer.unwrap_or_else(|e| restart::fail_early(e.fault(), &anyhow::Error::from(e)));

    // Set up the display as early as possible, so later failures can show their code.
    let mut screen = block_on(Tm1637Screen::new(
        peripherals.pins.gpio5,
        peripherals.pins.gpio6,
        Brightness::L5,
    ))
    .unwrap_or_else(|e| restart::fail_sounding(&mut buzzer, e.fault(), &anyhow::Error::from(e)));
    display::show_blocking(&mut screen, Readout::NoReading);

    // From here on, every failure shows its code and sounds it.
    if let Err(e) =
        logging::set_debug_targets(logging::MODULES.iter().chain(DEBUG_TARGETS).copied())
    {
        restart::fail(&mut screen, &mut buzzer, e.fault(), &anyhow::Error::from(e));
    }

    log::info!("Welcome to lector humedad!");
    log::info!("MQTT host: {}", config::MQTT_HOST);
    log::info!("WiFi SSID: {}", config::WIFI_SSID);

    let sysloop = EspSystemEventLoop::take().unwrap_or_else(|e| {
        restart::fail(
            &mut screen,
            &mut buzzer,
            Fault::Boot(BootFault::EventLoop),
            &anyhow::Error::new(e).context("taking the system event loop"),
        )
    });
    // NVS holds the RF calibration data that the WiFi driver reads.
    let nvs = EspDefaultNvsPartition::take().unwrap_or_else(|e| {
        restart::fail(
            &mut screen,
            &mut buzzer,
            Fault::Boot(BootFault::Nvs),
            &anyhow::Error::new(e).context("taking the default NVS partition"),
        )
    });
    let network =
        network::setup(&NETWORK, peripherals.modem, sysloop, Some(nvs)).unwrap_or_else(|e| {
            restart::fail(&mut screen, &mut buzzer, e.fault(), &anyhow::Error::from(e))
        });

    let adc1 = adc::adc1(peripherals.adc1).unwrap_or_else(|e| {
        restart::fail(&mut screen, &mut buzzer, e.fault(), &anyhow::Error::from(e))
    });

    // When choosing pins, remember:
    // - GPIO 0-4   --> ADC pins
    // - GPIO 9     --> Strapping pin (BOOT) (TRY TO AVOID, see links)
    // - GPIO 2,8   --> Strapping pin (BOOT) (TRY TO AVOID, see links)
    // - GPIO 20/21 --> UART RX/TX pins
    // - GPIO 5,6   --> TM1637 display CLK/DIO
    // - GPIO 10    --> Buzzer
    // See https://www.espboards.dev/blog/esp32-strapping-pins/
    // See https://esp32.com/viewtopic.php?p=83835

    let moisture_gauge = LatestGauge::new("moisture-01");
    let mut moisture_sensor = MoistureSensor::new(
        MOISTURE_SENSOR_01_CALIBRATION,
        peripherals.pins.gpio0,
        &adc1,
        Duration::from_millis(100),
    )
    .unwrap_or_else(|e| {
        restart::fail(&mut screen, &mut buzzer, e.fault(), &anyhow::Error::from(e))
    });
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
                mqtt::publish_loop(&gauges, &network.mqtt, PUBLISH_INTERVAL).await;
                ended(TaskFault::Publish)
            }),
            Box::pin(wifi_task(&mut network.wifi)),
        ];
        block_on(select_array(tasks)).0
    };

    // Normally, the code just loops, and nothing reaches beyond here.
    // --- //
    // The tasks were dropped at the end of the block above, so `screen` is free again.
    restart::fail(&mut screen, &mut buzzer, exit.fault, &exit.reason);
}

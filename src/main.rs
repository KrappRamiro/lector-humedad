//! Firmware for the moisture reader: reads the sensor, shows the value on the
//! display and publishes it over MQTT.

mod config;

use embassy_time::Duration;
use fak_core::{
    actionable::Actionables,
    device_config::{CalibrationSlot, CalibrationSlots},
    fault::TaskFault,
    gauge::{Gauge, GaugeSpec, LatestGauge},
    melody::kirby,
    meta::Identity,
    moisture::Calibration,
    tx_power::TxPower,
};
use fak_esp::{
    adc, boot,
    buzzer::PassiveBuzzer,
    device_config::{self, SettingsStore},
    display::{
        self,
        tm1637::{Brightness, Tm1637Screen},
    },
    metrics,
    moisture::MoistureSensor,
    mqtt, network, restart,
    sound::{self, SoundQueue},
    tasks,
    wifi::{self, LinkChange},
};

/// The name of the moisture sensor, in its topic and in its saved calibration.
const MOISTURE_SENSOR_01: &str = "moisture-01";

/// The calibration of a device that has none saved.
/// Measured on the first device: dry in the air, wet in a glass of water.
/// Each sensor unit needs its own, sent over MQTT on `config/desired`, which the device saves.
const MOISTURE_SENSOR_01_DEFAULT_CALIBRATION: Calibration = match Calibration::new(2707, 982) {
    Ok(calibration) => calibration,
    Err(_) => panic!("Moisture sensor 01: the default calibration is not valid"),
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
const PUBLISH_INTERVAL: mqtt::PublishInterval = match mqtt::PublishInterval::from_secs(60) {
    Some(interval) => interval,
    None => panic!("PUBLISH_INTERVAL must be above zero"),
};

/// Maximum WiFi transmit power, in units of 0.25 dBm.
/// The driver rounds it down to a supported step: 30 falls in `[28, 33]`, which gives 28, so 7 dBm
/// (`esp_wifi.h` in ESP-IDF v6.1).
/// Some ESP32-C3 Super Mini boards have a bad antenna design and can't connect at full power.
/// See <https://forum.arduino.cc/t/no-wifi-connect-with-esp32-c3-super-mini/1324046/24>
const WIFI_MAX_TX_POWER: TxPower = match TxPower::new(30) {
    Ok(power) => power,
    Err(_) => panic!("WIFI_MAX_TX_POWER must be 8 to 84"),
};

/// The tone of the passive buzzer, in hertz.
/// Tune it to the buzzer in use: its datasheet gives the resonant frequency, where it sounds loudest.
const BUZZER_FREQUENCY_HZ: u32 = 2048;

// The LEDC timer rejects 0, and that failure (`E-51`) can't be shown or sounded, so a bad value must fail the build.
const _: () = assert!(
    100 <= BUZZER_FREQUENCY_HZ && BUZZER_FREQUENCY_HZ <= 20_000,
    "BUZZER_FREQUENCY_HZ must be 100 to 20000, a tone people can hear"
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
    // lector-humedad has nothing to switch on or off.
    actionables: Actionables::NONE,
    identity: Identity {
        device_type: env!("CARGO_PKG_NAME"),
        model: "esp32-c3",
        firmware_version: config::FIRMWARE_VERSION,
        zone: config::ZONE,
    },
};

fn main() {
    let peripherals = boot::start(DEBUG_TARGETS);

    // The buzzer goes first, so a display failure, which can't show its code, still sounds it.
    // A buzzer failure can only be logged.
    // This board has a passive buzzer on GPIO10.
    // For an active buzzer, comment out the `PassiveBuzzer` line and uncomment the `ActiveBuzzer` one.
    // An active buzzer has one fixed tone, so remove every use of `sound` and `sounds` below too.
    let buzzer = PassiveBuzzer::new(
        peripherals.ledc.timer0,
        peripherals.ledc.channel0,
        peripherals.pins.gpio10,
        BUZZER_FREQUENCY_HZ,
    );
    // let buzzer = fak_esp::buzzer::ActiveBuzzer::new(peripherals.pins.gpio10);
    let mut buzzer = buzzer.unwrap_or_else(|e| restart::fail_early(e));

    // Set up the display as early as possible, so later failures can show their code.
    let mut screen = boot::screen(
        &mut buzzer,
        Tm1637Screen::new(
            peripherals.pins.gpio5,
            peripherals.pins.gpio6,
            Brightness::L5,
        ),
    );

    // From here on, every failure shows its code and sounds it.
    // This sound tells the user that the device is on, and that it starts to connect.
    sound::play_blocking(&mut buzzer, &kirby::PAUSE);
    log::info!("Welcome to lector humedad!");
    log::info!("MQTT host: {}", config::MQTT_HOST);
    log::info!("WiFi SSID: {}", config::WIFI_SSID);

    let nvs = boot::nvs(&mut screen, &mut buzzer);
    let settings = SettingsStore::open(nvs.clone());
    let network = boot::network(&mut screen, &mut buzzer, &NETWORK, peripherals.modem, nvs);

    let adc1 =
        adc::adc1(peripherals.adc1).unwrap_or_else(|e| restart::fail(&mut screen, &mut buzzer, e));

    // When choosing pins, remember:
    // - GPIO 0-4   --> ADC pins
    // - GPIO 9     --> Strapping pin (BOOT) (TRY TO AVOID, see links)
    // - GPIO 2,8   --> Strapping pin (BOOT) (TRY TO AVOID, see links)
    // - GPIO 20/21 --> UART RX/TX pins
    // - GPIO 5,6   --> TM1637 display CLK/DIO
    // - GPIO 10    --> Buzzer
    // See https://www.espboards.dev/blog/esp32-strapping-pins/
    // See https://esp32.com/viewtopic.php?p=83835

    let moisture_gauge =
        LatestGauge::new(const { GaugeSpec::new(MOISTURE_SENSOR_01, "%").with_range(0, 100) });
    // The voltage of the same sensor, for the person who calibrates it.
    let moisture_mv_gauge = LatestGauge::new(const { GaugeSpec::new("moisture-01-mv", "mV") });
    // One slot per calibrated sensor.
    // The `const` block makes a repeated name, or one that can't be saved, fail the build.
    let calibrations = const {
        CalibrationSlots::new([CalibrationSlot::new(
            MOISTURE_SENSOR_01,
            MOISTURE_SENSOR_01_DEFAULT_CALIBRATION,
        )])
    };
    let [moisture_calibration] = calibrations.each();
    settings.load(&calibrations);
    let mut moisture_sensor = MoistureSensor::new(
        moisture_calibration,
        peripherals.pins.gpio0,
        &adc1,
        Duration::from_millis(100),
    )
    .unwrap_or_else(|e| restart::fail(&mut screen, &mut buzzer, e));
    let gauges: [&dyn Gauge; 2] = [&moisture_gauge, &moisture_mv_gauge];

    // The melody tells the user that the setup is complete.
    log::info!("Setup complete");
    sound::play_blocking(&mut buzzer, &kirby::ONE_UP);

    // From here on, the sound task has the buzzer, and the other tasks leave their melodies in this queue.
    let sounds = SoundQueue::new();

    // The tasks never end. If one does, it's a bug, or the WiFi link stayed down too long.
    // Each task's exit carries its own code.
    let exit = tasks::run_until_exit([
        tasks::forever(
            TaskFault::Sensor,
            moisture_sensor.run(&moisture_gauge, &moisture_mv_gauge),
        ),
        tasks::forever(
            TaskFault::Display,
            display::display_loop(&moisture_gauge, &mut screen),
        ),
        tasks::forever(
            TaskFault::Publish,
            mqtt::publish_loop(&gauges, &network.mqtt, PUBLISH_INTERVAL),
        ),
        tasks::forever(
            TaskFault::Config,
            device_config::config_loop(&network.mqtt, &calibrations, &settings, || {
                sounds.play(&kirby::GET_TREASURE);
            }),
        ),
        tasks::forever(TaskFault::Sound, sounds.run(&mut buzzer)),
        tasks::forever(TaskFault::Metrics, metrics::metrics_loop(&network.mqtt)),
        tasks::until_error(wifi::monitor(&mut network.wifi, |change| {
            sounds.play(match change {
                LinkChange::Lost => &kirby::DOOR,
                LinkChange::Back => &kirby::HELPER,
            });
        })),
    ]);

    // Normally, the code just loops, and nothing reaches beyond here.
    // --- //
    // `run_until_exit` dropped the tasks, so `screen` and `buzzer` are free again.
    restart::fail(&mut screen, &mut buzzer, exit);
}

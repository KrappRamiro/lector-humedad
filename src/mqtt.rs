use anyhow::Context as _;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::with_timeout;
use esp_idf_svc::hal::delay::FreeRtos;
use esp_idf_svc::hal::task::block_on;
use esp_idf_svc::handle::RawHandle;
use esp_idf_svc::mqtt::client::EspMqttClient;
use esp_idf_svc::mqtt::client::{EspMqttEvent, EventPayload};
use esp_idf_svc::mqtt::client::{
    LwtConfiguration, Mqtt5ConnectionPropertyConfig, MqttClientConfiguration, MqttProtocolVersion,
    QoS,
};
use esp_idf_svc::sys::{
    esp, esp_mqtt5_client_set_publish_property, esp_mqtt5_publish_property_config_t,
};
use fak_core::topics::availability_topic;
use fak_core::{payload, topics::DeviceId};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Raised when the client connects.
/// Read by `wait_connected`, which main's `run()` calls once during boot.
/// It blocks the setup until the first connection, or fails after 30 seconds.
/// Nothing resets it, so `wait_connected` only answers "did it connect at least once".
static CONNECTED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// Raised when the client connects.
/// Read by the MQTT thread in its loop.
/// After every Connected, including reconnects, it publishes online.
static ONLINE_REQUESTED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

fn on_event(event: EspMqttEvent<'_>) {
    match event.payload() {
        EventPayload::Connected(_) => {
            CONNECTED.signal(());
            ONLINE_REQUESTED.signal(());
        }
        EventPayload::Disconnected => log::warn!("MQTT disconnected"),
        EventPayload::Error(_) => log::error!("MQTT error! See esp-mqtt log above"),
        _ => {}
    }
}

fn client_config<'a>(
    device_id: &'a DeviceId,
    password: &'a str,
    availability: &'a str,
) -> MqttClientConfiguration<'a> {
    MqttClientConfiguration {
        protocol_version: Some(MqttProtocolVersion::V5),
        client_id: Some(device_id.as_str()),
        disable_clean_session: true,
        keep_alive_interval: Some(Duration::from_secs(30)),
        lwt: Some(LwtConfiguration {
            topic: availability,
            payload: payload::OFFLINE.as_bytes(),
            qos: QoS::AtLeastOnce,
            retain: true,
        }),
        username: Some(device_id.as_str()),
        password: Some(password),
        mqtt5_connection_property: Some(Mqtt5ConnectionPropertyConfig {
            session_expiry_interval: Some(300),
            will_delay_interval: Some(60),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Proof that `start` ran. Its private field means that only `start` can build a `MqttHandle`
pub struct MqttHandle {
    _private: (),
}

/// Creates the MQTT client
pub fn start(
    device_id: &DeviceId,
    host: &str,
    port: u16,
    password: &str,
) -> anyhow::Result<MqttHandle> {
    let url = format!("mqtt://{host}:{port}");
    log::info!("connecting to the MQTT broker at {url}");
    let availability = availability_topic(device_id);
    let config = client_config(device_id, password, &availability);
    let client = EspMqttClient::new_cb(&url, &config, on_event).context("Creating MQTT client")?;

    let thread_device_id = device_id.clone();
    // TODO: supervise this thread. It drops the JoinHandle, so if the thread panics the client
    // dies with it, and the device keeps running with no MQTT and no failure on the display.
    // Runtime faults are parked for now (see the plan's open items).
    std::thread::Builder::new()
        .stack_size(6144)
        .spawn(move || mqtt_thread(client, thread_device_id))
        .context("Spawning MQTT thread")?;

    Ok(MqttHandle { _private: () })
}

pub fn wait_connected(timeout: embassy_time::Duration) -> anyhow::Result<()> {
    block_on(with_timeout(timeout, CONNECTED.wait()))
        .map_err(|_| anyhow::anyhow!("MQTT connect timeout"))
}

fn mqtt_thread(mut client: EspMqttClient<'static>, device_id: DeviceId) -> ! {
    let availability = availability_topic(&device_id);
    // EspMqttClient::publish todavia no tiene la posibilidad de enviar propiedades de MQTT 5, asi que hay que hacerlo a manopla
    let online_props: &'static esp_mqtt5_publish_property_config_t =
        Box::leak(Box::new(esp_mqtt5_publish_property_config_t::default()));

    loop {
        block_on(ONLINE_REQUESTED.wait());

        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());

        let body = payload::online(ts);

        // SAFETY: `client.handle()` is the live client, and `online_props` is `'static` (leaked
        // above). esp-mqtt stores this pointer without copying it and reads it on the next
        // publish, so it has to outlive the call. It only reads through it. Setting it before
        // every publish matters because the pointer stays in the client until replaced: a later
        // reading publish sets its own properties, and `online` must not reuse those.
        let result =
            esp!(unsafe { esp_mqtt5_client_set_publish_property(client.handle(), online_props) })
                .context("setting the online publish properties")
                .and_then(|()| {
                    client
                        .publish(&availability, QoS::AtLeastOnce, true, body.as_bytes())
                        .map(|_| ())
                        .context("publishing online")
                });
        match result {
            Ok(()) => log::info!("published online"),
            Err(e) => {
                // The signal was already consumed. Raise it again, or no `online` is ever sent
                // and the retained availability topic stays `offline` while the device runs.
                // The pause keeps a persistent failure from spinning this loop.
                log::warn!("online failed, retrying in 1 s: {e:#}");
                FreeRtos::delay_ms(1000);
                ONLINE_REQUESTED.signal(());
            }
        }
    }
}

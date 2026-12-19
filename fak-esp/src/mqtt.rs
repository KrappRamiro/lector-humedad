//! MQTT 5 client that publishes the device's availability and its readings, and receives its commands.
//!
//! [`start`] creates the client and a thread that publishes for it, and returns an [`MqttHandle`].
//! [`MqttHandle::wait_connected`] blocks until the broker accepts the connection.
//! [`network::setup`](crate::network::setup) does both steps, so a device that uses it only touches the handle.
//!
//! The device then uses the handle in two ways:
//!
//! - [`publish_loop`] sends the latest reading of each gauge every `interval`, as a task.
//! - [`MqttHandle::receive_command`] waits for the next command, in a task of its own.
//!   Only the names given to [`start`] arrive.
//!
//! Sending never blocks: the handle queues readings for the MQTT thread and drops the newest one when the queue is full.
use embassy_futures::select::{Either3, select3};
use embassy_sync::channel::Channel;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Ticker, with_timeout};
use esp_idf_svc::hal::delay::FreeRtos;
use esp_idf_svc::hal::task::block_on;
use esp_idf_svc::handle::RawHandle;
use esp_idf_svc::mqtt::client::EspMqttClient;
use esp_idf_svc::mqtt::client::{Details, EspMqttEvent, EventPayload};
use esp_idf_svc::mqtt::client::{
    LwtConfiguration, Mqtt5ConnectionPropertyConfig, MqttClientConfiguration, MqttProtocolVersion,
    QoS,
};
use esp_idf_svc::sys::{
    EspError, esp, esp_mqtt5_client_set_publish_property, esp_mqtt5_client_set_subscribe_property,
    esp_mqtt5_publish_property_config_t, esp_mqtt5_subscribe_property_config_t,
};
use fak_core::fault::{Fault, HasFault, MqttFault};
use fak_core::gauge::Gauge;
use fak_core::payload;
use fak_core::topics::{Topics, is_command_name};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Where the broker is and how to log in.
/// The user name is the device ID.
#[derive(Clone, Copy)]
pub struct Broker<'a> {
    /// Host name or IP address of the broker.
    pub host: &'a str,
    /// TCP port of the broker.
    pub port: u16,
    /// Password of the device's MQTT user.
    pub password: &'a str,
}

/// Why the MQTT client couldn't start or connect.
#[derive(Debug, thiserror::Error)]
pub enum MqttError {
    /// esp-mqtt refused to create the client.
    #[error("creating the MQTT client")]
    Client(#[source] EspError),
    /// The thread that publishes for the client couldn't be spawned.
    #[error("spawning the MQTT thread")]
    Thread(#[source] std::io::Error),
    /// The broker didn't accept the connection in time.
    #[error("the broker didn't accept the connection within {secs} s")]
    ConnectTimeout {
        /// The timeout that ran out, in seconds.
        secs: u64,
    },
    /// A command name is empty or holds `/`, `+` or `#`, so it can't be a topic segment.
    #[error("command name `{name}` is empty or holds `/`, `+` or `#`")]
    CommandName {
        /// The rejected name.
        name: &'static str,
    },
}

impl HasFault for MqttError {
    /// The code this failure shows on the display.
    fn fault(&self) -> Fault {
        Fault::Mqtt(match self {
            Self::Client(_) => MqttFault::Client,
            Self::Thread(_) => MqttFault::Thread,
            Self::ConnectTimeout { .. } => MqttFault::BrokerTimeout,
            Self::CommandName { .. } => MqttFault::CommandName,
        })
    }
}

/// A reading waiting to be published by the MQTT thread.
/// `payload` is the JSON body, already built by `payload::reading`.
struct QueuedReading {
    name: &'static str,
    payload: String,
}

/// A command the broker delivered to the device, read with [`MqttHandle::receive_command`].
///
/// The topic is `fak/v1/devices/{device_id}/commands/{name}`.
/// Publishers send commands without retain and with a message expiry.
/// The session is persistent (`session_expiry_interval` of 300 s), so the broker keeps commands sent with `QoS::AtLeastOnce` while the device is offline and delivers them up to 5 minutes late.
/// The device subscribes with "do not send retained messages", so a retained command is not sent again on reconnect.
/// Delivery is best effort: the device queues at most 4 commands.
/// A command that arrives while the queue is full is acknowledged to the broker and dropped with a warning, so the broker never sends it again.
/// A device that lists commands has to read them with [`MqttHandle::receive_command`] in a task of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// The matching entry of the device's command list, so no `String` is allocated.
    pub name: &'static str,
    /// The message body, as the publisher sent it.
    pub payload: Vec<u8>,
}

/// State that one client shares between its event callback, its thread, and its handle.
/// `start` builds one per client and leaks it, so each client has its own signals and queue.
struct Shared {
    /// Raised when the client connects.
    /// Read by `MqttHandle::wait_connected`, which the caller runs once during boot.
    /// It blocks until the first connection, or fails after the timeout given to `wait_connected`.
    /// `wait_connected` raises it again after reading it, so it answers "did it connect at least once" on every call.
    connected: Signal<CriticalSectionRawMutex, ()>,
    /// Raised when the client connects.
    /// Read by the MQTT thread in its loop.
    /// After every Connected, including reconnects, it publishes online.
    online_requested: Signal<CriticalSectionRawMutex, ()>,
    /// Raised when the client connects, and again after a failed subscribe while the link is up.
    /// Read by the MQTT thread, which then subscribes to every command topic.
    /// It is apart from `online_requested`, so a failed subscribe never holds back `online`.
    subscribe_requested: Signal<CriticalSectionRawMutex, ()>,
    /// True between Connected and Disconnected.
    /// A failed subscribe is retried only while it is true; the next Connected subscribes again anyway.
    link_up: AtomicBool,
    /// Readings go from the publish task to the MQTT thread through this queue.
    /// It holds 8 readings. When it is full, `send_reading` drops the new one.
    // TODO: dropping is temporary. Readings that cannot be sent must go to flash.
    readings: Channel<CriticalSectionRawMutex, QueuedReading, 8>,
    /// Commands go from the event callback to `MqttHandle::receive_command` through this queue.
    /// It holds 4 commands. When it is full, the callback drops the new one.
    commands: Channel<CriticalSectionRawMutex, Command, 4>,
}

impl Shared {
    const fn new() -> Self {
        Self {
            connected: Signal::new(),
            online_requested: Signal::new(),
            subscribe_requested: Signal::new(),
            link_up: AtomicBool::new(false),
            readings: Channel::new(),
            commands: Channel::new(),
        }
    }
}

// `EspMqttClient::new_cb` requires `FnMut(EspMqttEvent)`, so the event is taken by value.
#[allow(clippy::needless_pass_by_value)]
fn on_event(
    shared: &Shared,
    topics: &Topics,
    commands: &'static [&'static str],
    event: EspMqttEvent<'_>,
) {
    match event.payload() {
        EventPayload::Connected(_) => {
            shared.link_up.store(true, Ordering::Relaxed);
            shared.connected.signal(());
            shared.online_requested.signal(());
            shared.subscribe_requested.signal(());
        }
        EventPayload::Received {
            topic: Some(topic),
            data,
            details: Details::Complete,
            ..
        } => on_message(shared, topics, commands, topic, data),
        // Chunked messages carry no topic after the first chunk.
        // Commands are small, so a chunked message is not a command.
        EventPayload::Received { .. } => log::warn!("dropping a chunked MQTT message"),
        EventPayload::Disconnected => {
            shared.link_up.store(false, Ordering::Relaxed);
            log::warn!("MQTT disconnected");
        }
        EventPayload::Error(_) => log::error!("MQTT error! See esp-mqtt log above"),
        _ => {}
    }
}

/// Queues `data` as a [`Command`] when `topic` is one of this device's command topics.
fn on_message(
    shared: &Shared,
    topics: &Topics,
    commands: &'static [&'static str],
    topic: &str,
    data: &[u8],
) {
    let Some(name) = topics
        .parse_command(topic)
        .and_then(|name| commands.iter().copied().find(|command| *command == name))
    else {
        log::warn!("dropping a message on {topic}: not a command of this device");
        return;
    };
    let command = Command {
        name,
        payload: data.to_vec(),
    };
    if shared.commands.try_send(command).is_err() {
        log::warn!("commands queue full, dropping the command {name}");
    }
}

fn client_config<'a>(
    topics: &'a Topics,
    password: &'a str,
    availability: &'a str,
) -> MqttClientConfiguration<'a> {
    let device_id = topics.device_id().as_str();
    MqttClientConfiguration {
        protocol_version: Some(MqttProtocolVersion::V5),
        client_id: Some(device_id),
        disable_clean_session: true,
        keep_alive_interval: Some(Duration::from_secs(30)),
        lwt: Some(LwtConfiguration {
            topic: availability,
            payload: payload::OFFLINE.as_bytes(),
            qos: QoS::AtLeastOnce,
            retain: true,
        }),
        username: Some(device_id),
        password: Some(password),
        mqtt5_connection_property: Some(Mqtt5ConnectionPropertyConfig {
            session_expiry_interval: Some(300),
            will_delay_interval: Some(60),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// The handle of a started client.
/// Its private field means that only `start` can build a `MqttHandle`.
pub struct MqttHandle {
    shared: &'static Shared,
}

impl std::fmt::Debug for MqttHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MqttHandle").finish_non_exhaustive()
    }
}

impl MqttHandle {
    /// Queues a reading for the MQTT thread. It never waits.
    /// If the queue is full, it drops the reading and logs a warning.
    // TODO: replace the drop with persisting the reading to flash.
    pub fn send_reading(&self, name: &'static str, payload: String) {
        if self
            .shared
            .readings
            .try_send(QueuedReading { name, payload })
            .is_err()
        {
            log::warn!("readings queue full, dropping the reading of {name}");
        }
    }

    /// Blocks until the broker accepts the connection, or fails after `timeout`.
    ///
    /// # Errors
    ///
    /// Returns [`MqttError::ConnectTimeout`] if the client hasn't connected within `timeout`.
    pub fn wait_connected(&self, timeout: embassy_time::Duration) -> Result<(), MqttError> {
        block_on(with_timeout(timeout, self.shared.connected.wait())).map_err(|_| {
            MqttError::ConnectTimeout {
                secs: timeout.as_secs(),
            }
        })?;
        // `wait` takes the value out of the signal.
        // Raising it again keeps the answer for the next call.
        self.shared.connected.signal(());
        Ok(())
    }

    /// Waits for the next command the broker delivered.
    /// Only names in the `commands` list given to [`start`] arrive here.
    pub fn receive_command(&self) -> impl Future<Output = Command> {
        self.shared.commands.receive()
    }
}

/// Creates the MQTT client and the thread that publishes for it.
///
/// `topics` holds the device ID, which is the client ID and the user name, and builds every topic the client uses.
/// `commands` lists the command names the device accepts.
/// On every connection the thread subscribes to the command topic of each one, and [`MqttHandle::receive_command`] returns what arrives.
/// An empty list subscribes to nothing.
///
/// Each call leaks one small `Shared` struct, because the thread that uses it runs forever.
/// Call it once per boot.
///
/// # Errors
///
/// Returns [`MqttError::CommandName`] if a name in `commands` can't be a topic segment,
/// [`MqttError::Client`] if esp-mqtt can't create the client,
/// and [`MqttError::Thread`] if the publishing thread can't be spawned.
pub fn start(
    topics: &Topics,
    broker: Broker<'_>,
    commands: &'static [&'static str],
) -> Result<MqttHandle, MqttError> {
    if let Some(name) = commands.iter().copied().find(|name| !is_command_name(name)) {
        return Err(MqttError::CommandName { name });
    }
    let url = format!("mqtt://{}:{}", broker.host, broker.port);
    log::info!("connecting to the MQTT broker at {url}");
    let availability = topics.availability();
    let config = client_config(topics, broker.password, &availability);
    // One `Shared` per client, leaked to get a `&'static`.
    // `start` runs once per boot and the thread runs forever, so nothing would ever free it.
    let shared: &'static Shared = Box::leak(Box::new(Shared::new()));
    // The callback must be `Send + 'static`, so it owns its own copy of the topics.
    let callback_topics = topics.clone();
    let client = EspMqttClient::new_cb(&url, &config, move |event| {
        on_event(shared, &callback_topics, commands, event);
    })
    .map_err(MqttError::Client)?;

    let thread_topics = topics.clone();
    // TODO: supervise this thread. It drops the JoinHandle, so if the thread panics the client
    // dies with it, and the device keeps running with no MQTT and no failure on the display.
    // Runtime faults are parked for now (see section 11 of `docs/superpowers/specs/2026-12-11-fak-esp-design.md`).
    std::thread::Builder::new()
        .stack_size(6144)
        .spawn(move || mqtt_thread(client, &thread_topics, commands, shared))
        .map_err(MqttError::Thread)?;

    Ok(MqttHandle { shared })
}

/// How often [`publish_loop`] publishes, never zero.
///
/// A zero interval makes the ticker fire on every poll and floods the readings queue.
/// [`PublishInterval::new`] is a `const fn`, so a zero interval in a `const` fails the build.
///
/// ```no_run
/// use embassy_time::Duration;
/// use fak_esp::mqtt::PublishInterval;
///
/// const EVERY_MINUTE: PublishInterval = match PublishInterval::new(Duration::from_secs(60)) {
///     Some(interval) => interval,
///     None => panic!("the publish interval must be above zero"),
/// };
/// assert_eq!(EVERY_MINUTE.duration(), Duration::from_secs(60));
/// assert!(PublishInterval::new(Duration::from_secs(0)).is_none());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishInterval(embassy_time::Duration);

impl PublishInterval {
    /// Returns `None` if `interval` is zero.
    #[must_use]
    pub const fn new(interval: embassy_time::Duration) -> Option<Self> {
        if interval.as_ticks() == 0 {
            return None;
        }
        Some(Self(interval))
    }

    /// The interval as an [`embassy_time::Duration`].
    #[must_use]
    pub const fn duration(self) -> embassy_time::Duration {
        self.0
    }
}

/// Every `interval`, queues the latest reading of each gauge.
/// Gauges with no reading yet are skipped, so the retained message is never overwritten.
pub async fn publish_loop(gauges: &[&dyn Gauge], mqtt: &MqttHandle, interval: PublishInterval) {
    let mut ticker = Ticker::every(interval.duration());
    loop {
        ticker.next().await;
        for gauge in gauges {
            let Some(reading) = gauge.latest() else {
                continue;
            };
            mqtt.send_reading(gauge.name(), payload::reading(&reading));
        }
    }
}

/// The thread that handles every interaction with the MQTT broker.
fn mqtt_thread(
    mut client: EspMqttClient<'static>,
    topics: &Topics,
    commands: &'static [&'static str],
    shared: &Shared,
) -> ! {
    let availability = topics.availability();
    let command_topics: Vec<String> = commands.iter().map(|name| topics.command(name)).collect();
    // Retain handling 2: the broker sends no retained message when the device subscribes.
    // A retained command would otherwise run again on every reconnect.
    let subscribe_props: &'static esp_mqtt5_subscribe_property_config_t =
        Box::leak(Box::new(esp_mqtt5_subscribe_property_config_t {
            retain_handle: 2,
            ..Default::default()
        }));
    // EspMqttClient::publish can't send MQTT 5 properties yet, so they are set through the C API.
    let online_props: &'static esp_mqtt5_publish_property_config_t =
        Box::leak(Box::new(esp_mqtt5_publish_property_config_t::default()));
    let reading_props: &'static esp_mqtt5_publish_property_config_t =
        Box::leak(Box::new(esp_mqtt5_publish_property_config_t {
            message_expiry_interval: 180,
            ..Default::default()
        }));

    loop {
        match block_on(select3(
            shared.online_requested.wait(),
            shared.subscribe_requested.wait(),
            shared.readings.receive(),
        )) {
            Either3::Second(()) => {
                // The session is persistent, but a broker restarted without persistence forgets it.
                // Subscribing on every Connected covers that.
                if let Err((topic, e)) =
                    subscribe_commands(&mut client, &command_topics, subscribe_props)
                {
                    retry_subscribe(shared, topic, e);
                }
            }
            Either3::First(()) => {
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_secs());

                let body = payload::online(ts);

                // SAFETY: `client.handle()` is the live client, and `online_props` is `'static` (leaked
                // above). esp-mqtt stores this pointer without copying it and reads it on the next
                // publish, so it has to outlive the call. It only reads through it. Setting it before
                // every publish matters because the pointer stays in the client until replaced: a later
                // reading publish sets its own properties, and `online` must not reuse those.
                if let Err(e) = esp!(unsafe {
                    esp_mqtt5_client_set_publish_property(client.handle(), online_props)
                }) {
                    retry_online(shared, "setting the online publish properties", e);
                    continue;
                }
                match client.publish(&availability, QoS::AtLeastOnce, true, body.as_bytes()) {
                    Ok(_) => log::info!("published online"),
                    Err(e) => retry_online(shared, "publishing online", e),
                }
            }

            Either3::Third(QueuedReading { name, payload }) => {
                let topic = topics.reading(name);
                // SAFETY: only this thread calls the client. `reading_props` is `'static`
                // (leaked once, never mutated), so the pointer the C client keeps stays
                // valid even if a publish returns early. It is set before every publish,
                // so a leftover pointer is always overwritten first.
                if let Err(e) = esp!(unsafe {
                    esp_mqtt5_client_set_publish_property(client.handle(), reading_props)
                }) {
                    log::error!("setting the reading publish properties: {e}");
                    continue;
                }

                match client.publish(&topic, QoS::AtLeastOnce, true, payload.as_bytes()) {
                    Ok(_) => log::info!("published reading of {name}"),
                    Err(e) => log::warn!("publishing reading of {name} failed: {e:#}"),
                }
            }
        }
    }
}

/// Subscribes to every command topic with `QoS::AtLeastOnce`, setting `props` before each subscribe.
/// Returns the topic that failed and why.
fn subscribe_commands<'t>(
    client: &mut EspMqttClient<'static>,
    command_topics: &'t [String],
    props: &'static esp_mqtt5_subscribe_property_config_t,
) -> Result<(), (&'t str, EspError)> {
    for topic in command_topics {
        // SAFETY: `client.handle()` is the live client, and only this thread calls it.
        // `props` is `'static` (leaked once, never mutated): esp-mqtt stores the pointer without copying it and reads it on the next subscribe, so it has to outlive the call.
        // It only reads through it, and clears the pointer after that subscribe, so it is set before every one.
        esp!(unsafe { esp_mqtt5_client_set_subscribe_property(client.handle(), props) })
            .map_err(|e| (topic.as_str(), e))?;
        client
            .subscribe(topic, QoS::AtLeastOnce)
            .map_err(|e| (topic.as_str(), e))?;
    }
    Ok(())
}

/// Logs a failed `online` publish and asks the thread to try again in 1 s.
fn retry_online(shared: &Shared, step: &str, e: EspError) {
    // The signal was already consumed.
    // Raise it again, or no `online` is ever sent and the retained availability topic stays `offline` while the device runs.
    // The pause keeps a persistent failure from spinning this loop.
    log::warn!("online failed while {step}, retrying in 1 s: {e}");
    FreeRtos::delay_ms(1000);
    shared.online_requested.signal(());
}

/// Logs a failed subscribe and, while the link is up, asks the thread to subscribe again in 1 s.
/// While the link is down it waits: the next Connected raises `subscribe_requested` again.
fn retry_subscribe(shared: &Shared, topic: &str, e: EspError) {
    if shared.link_up.load(Ordering::Relaxed) {
        log::warn!("subscribing to {topic} failed, retrying in 1 s: {e}");
        FreeRtos::delay_ms(1000);
        shared.subscribe_requested.signal(());
    } else {
        log::warn!(
            "subscribing to {topic} failed while disconnected, retrying on the next connection: {e}"
        );
    }
}

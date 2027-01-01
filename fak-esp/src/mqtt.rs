//! MQTT 5 client that publishes the device's availability, readings and configuration, and receives its commands and settings.
//!
//! [`start`] creates the client and a thread that publishes for it, and returns an [`MqttHandle`].
//! [`MqttHandle::wait_connected`] blocks until the broker accepts the connection.
//! [`network::setup`](crate::network::setup) does both steps, so a device that uses it only touches the handle.
//!
//! The device then uses the handle in three ways:
//!
//! - [`publish_loop`] sends the latest reading of each gauge every `interval`, as a task.
//! - [`MqttHandle::receive_command`] waits for the next command, in a task of its own.
//!   Only the actionables given to [`start`] arrive.
//! - [`device_config::config_loop`](crate::device_config::config_loop) receives the settings and reports the ones in use, as a task.
//!
//! Sending never blocks: the handle queues readings for the MQTT thread and drops the newest one when the queue is full.
//! A new configuration report replaces one that was not sent yet.
use embassy_futures::select::{Either4, select4};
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
use fak_core::topics::{ActionableIds, Topics};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::{diagnostics, sntp};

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
}

impl HasFault for MqttError {
    /// The code this failure shows on the display.
    fn fault(&self) -> Fault {
        Fault::Mqtt(match self {
            Self::Client(_) => MqttFault::Client,
            Self::Thread(_) => MqttFault::Thread,
            Self::ConnectTimeout { .. } => MqttFault::BrokerTimeout,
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
/// The topic is `fak/v1/devices/{device_id}/actionables/{actionable}/command`.
/// Publishers send commands without retain and with a message expiry.
/// The session is persistent (`session_expiry_interval` of 300 s), so the broker keeps commands sent with `QoS::AtLeastOnce` while the device is offline and delivers them up to 5 minutes late.
/// The device subscribes with "do not send retained messages", so a retained command is not sent again on reconnect.
/// Delivery is best effort: the device queues at most 4 commands.
/// A command that arrives while the queue is full is acknowledged to the broker and dropped with a warning, so the broker never sends it again.
/// A device that lists actionables has to read them with [`MqttHandle::receive_command`] in a task of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// The matching entry of the device's list of actionables, so no `String` is allocated.
    pub actionable: &'static str,
    /// The message body, as the publisher sent it.
    pub payload: Vec<u8>,
}

/// What arrived on `config/desired`, read with `MqttHandle::receive_desired`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DesiredMessage {
    /// A document, as the publisher sent it.
    Document(Vec<u8>),
    /// A document that doesn't fit in the receive buffer, so the device dropped it.
    TooBig {
        /// The size of the document.
        bytes: usize,
    },
    /// An empty payload: someone deleted the retained document.
    Cleared,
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
    /// Read by the MQTT thread, which then subscribes to `config/desired` and to every command topic.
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
    /// The newest `config/desired` goes from the event callback to `MqttHandle::receive_desired`.
    /// Each document holds every setting, so a newer one replaces one nobody has read yet.
    desired: Signal<CriticalSectionRawMutex, DesiredMessage>,
    /// The newest `config/reported` goes from `MqttHandle::report_config` to the MQTT thread.
    report: Signal<CriticalSectionRawMutex, String>,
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
            desired: Signal::new(),
            report: Signal::new(),
        }
    }
}

// `EspMqttClient::new_cb` requires `FnMut(EspMqttEvent)`, so the event is taken by value.
#[expect(
    clippy::needless_pass_by_value,
    reason = "`new_cb` passes the event by value"
)]
fn on_event(
    shared: &Shared,
    topics: &Topics,
    config_desired: &str,
    actionables: &'static [&'static str],
    event: EspMqttEvent<'_>,
) {
    match event.payload() {
        EventPayload::Connected(_) => {
            shared.link_up.store(true, Ordering::Relaxed);
            shared.connected.signal(());
            shared.online_requested.signal(());
            shared.subscribe_requested.signal(());
        }
        // A message bigger than the receive buffer arrives in chunks, and only the first one has the topic.
        EventPayload::Received {
            topic: Some(topic),
            data,
            details,
            ..
        } if topic == config_desired => shared.desired.signal(match details {
            Details::Complete if data.is_empty() => DesiredMessage::Cleared,
            Details::Complete => DesiredMessage::Document(data.to_vec()),
            Details::InitialChunk(chunk) => DesiredMessage::TooBig {
                bytes: chunk.total_data_size,
            },
            Details::SubsequentChunk(chunk) => DesiredMessage::TooBig {
                bytes: chunk.total_data_size,
            },
        }),
        EventPayload::Received {
            topic: Some(topic),
            data,
            details: Details::Complete,
            ..
        } => on_command(shared, topics, actionables, topic, data),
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
fn on_command(
    shared: &Shared,
    topics: &Topics,
    actionables: &'static [&'static str],
    topic: &str,
    data: &[u8],
) {
    let Some(actionable) = topics
        .parse_command(topic)
        .and_then(|id| actionables.iter().copied().find(|known| *known == id))
    else {
        log::warn!("dropping a message on {topic}: not a command of this device");
        return;
    };
    let command = Command {
        actionable,
        payload: data.to_vec(),
    };
    if shared.commands.try_send(command).is_err() {
        log::warn!("commands queue full, dropping the command for {actionable}");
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
            // Without it, esp-mqtt announces the size of its receive buffer (1024 bytes), and the broker drops a bigger message without telling anyone.
            // With it, such a message arrives in chunks, so the device can report that it is too big.
            maximum_packet_size: Some(4096),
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
    /// Only the actionables given to [`start`] arrive here.
    pub fn receive_command(&self) -> impl Future<Output = Command> {
        self.shared.commands.receive()
    }

    /// Waits for the next message on `config/desired`. Only `config_loop` may call it: a second caller would take messages away from it.
    /// The broker sends the retained document again on every connection, so the same one can arrive many times.
    pub(crate) fn receive_desired(&self) -> impl Future<Output = DesiredMessage> {
        self.shared.desired.wait()
    }

    /// Publishes `document` on `config/reported`. It never waits.
    /// A failed publish is only logged, so the caller reports again from time to time.
    pub(crate) fn report_config(&self, document: String) {
        self.shared.report.signal(document);
    }
}

/// Creates the MQTT client and the thread that publishes for it.
///
/// `topics` holds the device ID, which is the client ID and the user name, and builds every topic the client uses.
/// `actionables` lists what the device accepts commands for.
/// On every connection the thread subscribes to the command topic of each one, and [`MqttHandle::receive_command`] returns what arrives.
/// It also subscribes to `config/desired`, for [`config_loop`](crate::device_config::config_loop).
///
/// Each call leaks one small `Shared` struct, because the thread that uses it runs forever.
/// Call it once per boot.
///
/// # Errors
///
/// Returns [`MqttError::Client`] if esp-mqtt can't create the client,
/// and [`MqttError::Thread`] if the publishing thread can't be spawned.
pub fn start(
    topics: &Topics,
    broker: Broker<'_>,
    actionables: ActionableIds,
) -> Result<MqttHandle, MqttError> {
    let actionables = actionables.ids();
    let url = format!("mqtt://{}:{}", broker.host, broker.port);
    log::info!("connecting to the MQTT broker at {url}");
    let availability = topics.availability();
    let config = client_config(topics, broker.password, &availability);
    // One `Shared` per client, leaked to get a `&'static`.
    // `start` runs once per boot and the thread runs forever, so nothing would ever free it.
    let shared: &'static Shared = Box::leak(Box::new(Shared::new()));
    // The callback must be `Send + 'static`, so it owns its own copy of the topics.
    let callback_topics = topics.clone();
    let config_desired = topics.config_desired();
    let client = EspMqttClient::new_cb(&url, &config, move |event| {
        on_event(
            shared,
            &callback_topics,
            &config_desired,
            actionables,
            event,
        );
    })
    .map_err(MqttError::Client)?;

    let thread_topics = topics.clone();
    // The JoinHandle is dropped because the thread never returns, and a panic in it restarts the whole device (the target aborts on panic).
    // TODO: show that restart to the user. Runtime faults are parked for now (see section 11 of `docs/superpowers/specs/2026-12-11-fak-esp-design.md`).
    std::thread::Builder::new()
        .stack_size(6144)
        .spawn(move || mqtt_thread(client, &thread_topics, actionables, shared))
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
    actionables: &'static [&'static str],
    shared: &Shared,
) -> ! {
    let availability = topics.availability();
    let config_reported = topics.config_reported();
    // Retain handling 2: the broker sends no retained message when the device subscribes.
    // A retained command would otherwise run again on every reconnect.
    let command_props: SubscribeProps =
        Box::leak(Box::new(esp_mqtt5_subscribe_property_config_t {
            retain_handle: 2,
            ..Default::default()
        }));
    // Retain handling 0: the broker sends the retained message on every subscribe.
    // That is how a device that was off gets its settings.
    let desired_props: SubscribeProps =
        Box::leak(Box::new(esp_mqtt5_subscribe_property_config_t {
            retain_handle: 0,
            ..Default::default()
        }));
    let mut subscriptions = vec![(topics.config_desired(), desired_props)];
    subscriptions.extend(
        actionables
            .iter()
            .map(|id| (topics.command(id), command_props)),
    );
    // EspMqttClient::publish can't send MQTT 5 properties yet, so they are set through the C API.
    // The availability and the reported configuration describe the device until they change, so they never expire.
    let state_props: &'static esp_mqtt5_publish_property_config_t =
        Box::leak(Box::new(esp_mqtt5_publish_property_config_t::default()));
    let reading_props: &'static esp_mqtt5_publish_property_config_t =
        Box::leak(Box::new(esp_mqtt5_publish_property_config_t {
            message_expiry_interval: 180,
            ..Default::default()
        }));

    loop {
        match block_on(select4(
            shared.online_requested.wait(),
            shared.subscribe_requested.wait(),
            shared.readings.receive(),
            shared.report.wait(),
        )) {
            Either4::Second(()) => {
                // The session is persistent, but a broker restarted without persistence forgets it.
                // Subscribing on every Connected covers that.
                if let Err((topic, e)) = subscribe_all(&mut client, &subscriptions) {
                    retry_subscribe(shared, topic, e);
                }
            }
            Either4::First(()) => {
                let body = payload::online(sntp::unix_secs());

                // SAFETY: `client.handle()` is the live client, and `state_props` is `'static` (leaked above).
                // esp-mqtt stores this pointer without copying it and reads it on the next publish, so it has to outlive the call.
                // It only reads through it.
                // The properties are set before every publish because esp-mqtt forgets them once it has built the message.
                if let Err(e) = esp!(unsafe {
                    esp_mqtt5_client_set_publish_property(client.handle(), state_props)
                }) {
                    retry_online(shared, "setting the online publish properties", e);
                    continue;
                }
                match client.publish(&availability, QoS::AtLeastOnce, true, body.as_bytes()) {
                    Ok(_) => log::info!("queued online"),
                    Err(e) => retry_online(shared, "publishing online", e),
                }
            }

            Either4::Third(QueuedReading { name, payload }) => {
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
                    Ok(_) => log::info!("queued reading of {name}"),
                    Err(e) => log::warn!("publishing reading of {name} failed: {e:#}"),
                }
            }

            Either4::Fourth(document) => {
                // SAFETY: the same as for `online` above: the live client, called only by this thread, and a `'static` pointer set before every publish.
                if let Err(e) = esp!(unsafe {
                    esp_mqtt5_client_set_publish_property(client.handle(), state_props)
                }) {
                    log::error!("setting the report publish properties: {e}");
                    continue;
                }
                match client.publish(
                    &config_reported,
                    QoS::AtLeastOnce,
                    true,
                    document.as_bytes(),
                ) {
                    Ok(_) => log::info!("queued the configuration in use"),
                    Err(e) => log::warn!("publishing the configuration in use failed: {e:#}"),
                }
                diagnostics::log_memory("MQTT");
            }
        }
    }
}

/// The MQTT 5 properties of one subscription, leaked because esp-mqtt keeps the pointer.
type SubscribeProps = &'static esp_mqtt5_subscribe_property_config_t;

/// Subscribes to every topic with `QoS::AtLeastOnce`, each with its own properties.
/// Returns the topic that failed and why.
fn subscribe_all<'t>(
    client: &mut EspMqttClient<'static>,
    subscriptions: &'t [(String, SubscribeProps)],
) -> Result<(), (&'t str, EspError)> {
    for (topic, props) in subscriptions {
        // SAFETY: `client.handle()` is the live client, and only this thread calls it.
        // `props` is `'static` (leaked once, never mutated): esp-mqtt stores the pointer without copying it and reads it on the next subscribe, so it has to outlive the call.
        // It only reads through it, and clears the pointer after that subscribe, so it is set before every one.
        esp!(unsafe { esp_mqtt5_client_set_subscribe_property(client.handle(), *props) })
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

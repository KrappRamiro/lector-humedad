//! MQTT 5 client that publishes what the device is, measures and does, and receives its commands and settings.
//!
//! [`start`] creates the client and a thread that publishes for it, and returns an [`MqttHandle`].
//! [`MqttHandle::wait_connected`] blocks until the broker accepts the connection.
//! [`network::setup`](crate::network::setup) does both steps, so a device that uses it only touches the handle.
//!
//! The device then uses the handle in four ways:
//!
//! - [`publish_loop`] describes the gauges on `meta/capabilities`, and sends the latest reading of each one every `interval`, as a task.
//! - [`metrics_loop`](crate::metrics::metrics_loop) sends the health of the device, as a task.
//! - [`switch_loop`](crate::switch::switch_loop) runs the commands, and reports the state of each switch, as a task.
//! - [`device_config::config_loop`](crate::device_config::config_loop) receives the settings and reports the ones in use, as a task.
//!
//! Sending never blocks: the handle queues readings for the MQTT thread and drops the newest one when the queue is full.
//! A new configuration report replaces one that was not sent yet.
//!
//! What describes the device (its availability, identity, capabilities and switch states) is sent again after every connection.
//! If one of those fails, the device tries again within 1 s, from that one on. The other messages are only logged when they fail.
use embassy_futures::select::{Either, Either6, select, select6};
use embassy_sync::channel::Channel;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Ticker, Timer, with_timeout};
use esp_idf_svc::hal::task::block_on;
use esp_idf_svc::handle::RawHandle;
use esp_idf_svc::mqtt::client::EspMqttClient;
use esp_idf_svc::mqtt::client::{Details, EspMqttEvent, EventPayload};
use esp_idf_svc::mqtt::client::{
    LwtConfiguration, Mqtt5ConnectionPropertyConfig, MqttClientConfiguration, MqttProtocolVersion,
    QoS,
};
use esp_idf_svc::sys::{
    EspError, esp, esp_event_base_t, esp_mqtt_client_register_event,
    esp_mqtt_event_id_t_MQTT_EVENT_DATA, esp_mqtt_event_t, esp_mqtt5_client_set_publish_property,
    esp_mqtt5_client_set_subscribe_property, esp_mqtt5_publish_property_config_t,
    esp_mqtt5_subscribe_property_config_t,
};
use fak_core::actionable::{self, Actionables, CommandError, SwitchState};
use fak_core::fault::{Fault, HasFault, MqttFault};
use fak_core::gauge::{self, Gauge};
pub use fak_core::interval::PublishInterval;
use fak_core::meta::{self, Identity};
use fak_core::newest::NewestByName;
use fak_core::payload;
use fak_core::topics::Topics;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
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
    expiry_s: u32,
}

/// How to answer a command: the sender asked for a `result` and gave this `correlationData`, which can be empty.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReplyTo {
    correlation: Vec<u8>,
}

/// The answer to a command, waiting to be published by the MQTT thread.
struct QueuedResult {
    actionable: &'static str,
    payload: String,
    reply_to: ReplyTo,
}

/// The state of one switch, as its `state` topic shows it.
struct ReportedState {
    actionable: &'static str,
    payload: String,
    /// True until the MQTT thread has sent this payload on the current connection.
    owed: bool,
}

/// The most bytes of `correlationData` that the device keeps to answer a command.
const MAX_CORRELATION_BYTES: usize = 128;

/// A command the broker delivered to the device, read with [`MqttHandle::receive_command`].
///
/// The topic is `fak/v1/devices/{device_id}/actionables/{actionable}/command`.
/// Publishers send commands without retain and with a message expiry.
/// The session is persistent (`session_expiry_interval` of 300 s), so the broker keeps commands sent with `QoS::AtLeastOnce` while the device is offline and delivers them up to 5 minutes late.
/// The device subscribes with "do not send retained messages", so a retained command is not sent again on reconnect.
///
/// The same command can arrive twice: esp-mqtt acknowledges it after the device has it, and a link that drops in between makes the broker send it again.
/// So a command carries an absolute value, and running it again changes nothing.
///
/// Only the newest valid command of each actionable waits. The one it replaces is answered with `superseded`.
/// A command that is not valid is refused when it arrives, so it never replaces a valid `off`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// The matching ID in the device's list of actionables, so no `String` is allocated.
    pub actionable: &'static str,
    /// The state it asks for.
    pub state: SwitchState,
    /// How to answer, or `None` if the sender didn't ask for a `result`.
    reply_to: Option<ReplyTo>,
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
    /// Read by the MQTT thread, which then owes the broker everything that describes the device.
    session_started: Signal<CriticalSectionRawMutex, ()>,
    /// True between Connected and Disconnected.
    /// What the thread owes is tried only while it is true; the next Connected starts again anyway.
    link_up: AtomicBool,
    /// Readings go from the publish task to the MQTT thread through this queue.
    /// It holds 8 readings. When it is full, `send_reading` drops the new one.
    // TODO: dropping is temporary. Readings that cannot be sent must go to flash.
    readings: Channel<CriticalSectionRawMutex, QueuedReading, 8>,
    /// Commands go from the event handlers to `MqttHandle::receive_command` through this queue, the newest of each actionable.
    commands: Mutex<NewestByName<Command>>,
    /// Raised after a command enters `commands`.
    command_arrived: Signal<CriticalSectionRawMutex, ()>,
    /// Whether the handler that reads the reply properties is registered. See [`on_data`].
    reply_handler_ready: AtomicBool,
    /// Whether [`on_event`] took the message of the current event, so [`on_data`] must not.
    taken: AtomicBool,
    /// Answers go to the MQTT thread through this queue.
    /// It holds 8 answers. When it is full, the new one is dropped, and its sender has to read `state`.
    results: Channel<CriticalSectionRawMutex, QueuedResult, 8>,
    /// The state of each switch, one entry for each one that has reported.
    states: Mutex<Vec<ReportedState>>,
    /// Raised after a change in `states`.
    state_changed: Signal<CriticalSectionRawMutex, ()>,
    /// The `meta/capabilities` document goes from `publish_loop` to the MQTT thread, which keeps it.
    capabilities: Signal<CriticalSectionRawMutex, String>,
    /// The newest `meta/metrics` goes from `MqttHandle::send_metrics` to the MQTT thread.
    metrics: Signal<CriticalSectionRawMutex, String>,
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
            session_started: Signal::new(),
            link_up: AtomicBool::new(false),
            readings: Channel::new(),
            commands: Mutex::new(NewestByName::new()),
            command_arrived: Signal::new(),
            reply_handler_ready: AtomicBool::new(false),
            taken: AtomicBool::new(false),
            results: Channel::new(),
            states: Mutex::new(Vec::new()),
            state_changed: Signal::new(),
            capabilities: Signal::new(),
            metrics: Signal::new(),
            desired: Signal::new(),
            report: Signal::new(),
        }
    }

    /// Keeps the new state of a switch, and makes the MQTT thread publish it.
    fn report_state(&self, actionable: &'static str, state: SwitchState, ts: u64) {
        let payload = actionable::state(state, ts);
        let mut states = lock(&self.states);
        if let Some(reported) = states
            .iter_mut()
            .find(|reported| reported.actionable == actionable)
        {
            reported.payload = payload;
            reported.owed = true;
        } else {
            states.push(ReportedState {
                actionable,
                payload,
                owed: true,
            });
        }
        drop(states);
        self.state_changed.signal(());
    }

    /// Queues the answer to a command, if its sender asked for one. It never waits.
    fn answer(
        &self,
        actionable: &'static str,
        reply_to: Option<ReplyTo>,
        outcome: &Result<(), CommandError>,
    ) {
        let Some(reply_to) = reply_to else {
            return;
        };
        let result = QueuedResult {
            actionable,
            payload: actionable::result(outcome),
            reply_to,
        };
        if self.results.try_send(result).is_err() {
            log::warn!("results queue full, dropping the answer of {actionable}");
        }
    }
}

/// Locks `mutex`. A panic restarts the device, so no thread is left to see a poisoned lock.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the event handlers need. `start` leaks one, because the client calls them until the device restarts.
struct HandlerContext {
    shared: &'static Shared,
    topics: Topics,
    config_desired: String,
    actionables: Actionables,
}

// `EspMqttClient::new_cb` requires `FnMut(EspMqttEvent)`, so the event is taken by value.
#[expect(
    clippy::needless_pass_by_value,
    reason = "`new_cb` passes the event by value"
)]
fn on_event(context: &HandlerContext, event: EspMqttEvent<'_>) {
    let shared = context.shared;
    match event.payload() {
        EventPayload::Connected(_) => {
            shared.link_up.store(true, Ordering::Relaxed);
            shared.connected.signal(());
            shared.session_started.signal(());
        }
        EventPayload::Received {
            topic,
            data,
            details,
            ..
        } => {
            // Written on every message, so `on_data` never reads the answer of an older one.
            let take = !shared.reply_handler_ready.load(Ordering::Acquire);
            shared.taken.store(take, Ordering::Release);
            match (topic, details) {
                // A message bigger than the receive buffer arrives in chunks, and only the first one has the topic.
                (Some(topic), details) if topic == context.config_desired => {
                    shared.desired.signal(match details {
                        Details::Complete if data.is_empty() => DesiredMessage::Cleared,
                        Details::Complete => DesiredMessage::Document(data.to_vec()),
                        Details::InitialChunk(chunk) => DesiredMessage::TooBig {
                            bytes: chunk.total_data_size,
                        },
                        Details::SubsequentChunk(chunk) => DesiredMessage::TooBig {
                            bytes: chunk.total_data_size,
                        },
                    });
                }
                (Some(topic), Details::Complete) => {
                    if take {
                        on_command(context, topic, data, None);
                    }
                }
                // Commands are small, so a chunked message is not a command.
                _ => log::warn!("dropping a chunked MQTT message"),
            }
        }
        EventPayload::Disconnected => {
            shared.link_up.store(false, Ordering::Relaxed);
            log::warn!("MQTT disconnected");
        }
        EventPayload::Error(_) => log::error!("MQTT error! See esp-mqtt log above"),
        _ => {}
    }
}

/// Receives the commands with their reply properties, which `EspMqttEvent` doesn't expose.
///
/// ESP-IDF calls it for each `MQTT_EVENT_DATA`, right after [`on_event`] and with the event loop locked.
/// `EspMqttClient::new_cb` starts the client before this handler can be registered, so an early command arrives only at `on_event`.
/// `taken` says whether that happened, so exactly one of the two takes each command.
///
/// # Safety
///
/// `argument` must point to a [`HandlerContext`] that is never freed, and `data` to the `esp_mqtt_event_t` of a data event.
unsafe extern "C" fn on_data(
    argument: *mut c_void,
    _base: esp_event_base_t,
    _id: i32,
    data: *mut c_void,
) {
    // SAFETY: `start` registers this function with a leaked `HandlerContext`.
    let context = unsafe { &*argument.cast::<HandlerContext>() };
    // SAFETY: esp-mqtt posts this event with a pointer to its `esp_mqtt_event_t`, valid until the handlers return.
    let event = unsafe { &*data.cast::<esp_mqtt_event_t>() };
    // Only a whole message has properties that are safe to read.
    // esp-mqtt doesn't check them against its buffer, so in a chunked message they can point past it.
    let whole = event.current_data_offset == 0
        && event.data_len >= 0
        && event.data_len == event.total_data_len;
    if context.shared.taken.load(Ordering::Acquire) || !whole {
        return;
    }
    // SAFETY: in a whole message, each pointer is null or points to as many bytes as its length says, in the receive buffer.
    let (topic, payload) = unsafe {
        (
            bytes(event.topic, event.topic_len),
            bytes(event.data, event.data_len),
        )
    };
    let Ok(topic) = str::from_utf8(topic) else {
        return;
    };
    if topic == context.config_desired {
        return;
    }
    // SAFETY: with MQTT 5, esp-mqtt allocates the properties with the client, and fills them before it posts this event.
    let reply_to = unsafe { event.property.as_ref() }.and_then(|property| {
        // esp-mqtt checks the length of the response topic against the message, but not this one.
        // The broker refuses a message whose properties don't add up, and this limit keeps the read near the buffer if one doesn't.
        if usize::from(property.correlation_data_len) > MAX_CORRELATION_BYTES {
            log::warn!("no answer for a command on {topic}: its correlation data is over {MAX_CORRELATION_BYTES} bytes");
            return None;
        }
        // SAFETY: the same as for the topic above, and the correlation data also relies on the broker, as the comment before says.
        let (response_topic, correlation) = unsafe {
            (
                bytes(property.response_topic, property.response_topic_len),
                bytes(
                    property.correlation_data,
                    i32::from(property.correlation_data_len),
                ),
            )
        };
        reply_to(&context.topics, topic, response_topic, correlation)
    });
    on_command(context, topic, payload, reply_to);
}

/// The `len` bytes at `pointer`, or none if it is null or `len` is not positive.
///
/// # Safety
///
/// If `pointer` is not null, it must point to `len` bytes that stay valid and unchanged for `'a`.
unsafe fn bytes<'a>(pointer: *const core::ffi::c_char, len: i32) -> &'a [u8] {
    match usize::try_from(len) {
        // SAFETY: the caller promises it.
        Ok(len) if len > 0 && !pointer.is_null() => unsafe {
            core::slice::from_raw_parts(pointer.cast(), len)
        },
        _ => &[],
    }
}

/// How to answer the command that arrived on `topic`, or `None` if its sender gets no answer.
fn reply_to(
    topics: &Topics,
    topic: &str,
    response_topic: &[u8],
    correlation: &[u8],
) -> Option<ReplyTo> {
    if response_topic.is_empty() {
        return None;
    }
    // The device answers only on its own `result` topic: a message must not make it publish wherever it says.
    let own_topic = topics.result(topics.parse_command(topic)?);
    if response_topic != own_topic.as_bytes() {
        log::warn!("no answer for a command on {topic}: its response topic is not {own_topic}");
        return None;
    }
    Some(ReplyTo {
        correlation: correlation.to_vec(),
    })
}

/// Checks `payload` and queues it as a [`Command`] when `topic` is one of this device's command topics.
/// It runs on the task of esp-mqtt, so it never waits for the network.
fn on_command(context: &HandlerContext, topic: &str, payload: &[u8], reply_to: Option<ReplyTo>) {
    let shared = context.shared;
    let switches = context.actionables.switches();
    let Some(actionable) = context
        .topics
        .parse_command(topic)
        .and_then(|id| switches.iter().find(|switch| switch.id == id))
        .map(|switch| switch.id)
    else {
        log::warn!("dropping a message on {topic}: not a command of this device");
        return;
    };
    let state = match actionable::parse_command(payload) {
        Ok(state) => state,
        Err(e) => {
            log::warn!("refusing a command for {actionable}: {e}");
            shared.answer(actionable, reply_to, &Err(e));
            return;
        }
    };
    let command = Command {
        actionable,
        state,
        reply_to,
    };
    let replaced = lock(&shared.commands).put(actionable, command);
    shared.command_arrived.signal(());
    if let Some(replaced) = replaced {
        log::warn!("a newer command for {actionable} replaces one that didn't run yet");
        shared.answer(
            actionable,
            replaced.reply_to,
            &Err(CommandError::Superseded),
        );
    }
    diagnostics::log_memory("esp-mqtt");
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
    actionables: Actionables,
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
    ///
    /// The broker drops the reading after `expiry_s` seconds without a newer one.
    pub fn send_reading(&self, name: &'static str, payload: String, expiry_s: u32) {
        if self
            .shared
            .readings
            .try_send(QueuedReading {
                name,
                payload,
                expiry_s,
            })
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

    /// The actionables given to [`start`].
    #[must_use]
    pub const fn actionables(&self) -> Actionables {
        self.actionables
    }

    /// Waits for the next command the broker delivered.
    /// Only the actionables given to [`start`] arrive here.
    /// Only one task may call it: [`switch_loop`](crate::switch::switch_loop), in a device that uses it.
    pub async fn receive_command(&self) -> Command {
        loop {
            // The lock is released before waiting.
            let next = lock(&self.shared.commands).take();
            if let Some((_, command)) = next {
                return command;
            }
            self.shared.command_arrived.wait().await;
        }
    }

    /// Answers `command` on its `result` topic, if its sender asked for it. It never waits.
    pub fn answer(&self, command: Command, outcome: &Result<(), CommandError>) {
        self.shared
            .answer(command.actionable, command.reply_to, outcome);
    }

    /// Publishes the state of a switch on its `state` topic, now and after every connection. It never waits.
    /// `ts` is when the last command ran, or when the device put the switch in its safe value, in Unix seconds.
    pub fn report_state(&self, actionable: &'static str, state: SwitchState, ts: u64) {
        self.shared.report_state(actionable, state, ts);
    }

    /// Publishes `document` on `meta/metrics`. It never waits, and a device that is offline drops it.
    pub(crate) fn send_metrics(&self, document: String) {
        self.shared.metrics.signal(document);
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
/// `identity` goes to `meta/identity` after every connection.
/// `actionables` lists what the device accepts commands for.
/// On every connection the thread subscribes to the command topic of each one, and [`MqttHandle::receive_command`] returns what arrives.
/// It also subscribes to `config/desired`, for [`config_loop`](crate::device_config::config_loop).
///
/// The first connection publishes the `safe_value` of each switch as its state.
/// So every output must already be in it: create each [`GpioSwitch`](crate::switch::GpioSwitch) before the network.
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
    identity: &Identity<'_>,
    actionables: Actionables,
) -> Result<MqttHandle, MqttError> {
    let url = format!("mqtt://{}:{}", broker.host, broker.port);
    log::info!("connecting to the MQTT broker at {url}");
    let availability = topics.availability();
    let config = client_config(topics, broker.password, &availability);
    // One `Shared` per client, leaked to get a `&'static`.
    // `start` runs once per boot and the thread runs forever, so nothing would ever free it.
    let shared: &'static Shared = Box::leak(Box::new(Shared::new()));
    // The broker can still hold the states from before this boot, and the tasks that report the new ones start much later.
    // So the safe states are owed from the start, and they go out before `online`.
    for switch in actionables.switches() {
        shared.report_state(switch.id, switch.safe_value, sntp::unix_secs());
    }
    // Both handlers run until the device restarts, so their context is leaked too.
    let context: &'static HandlerContext = Box::leak(Box::new(HandlerContext {
        shared,
        topics: topics.clone(),
        config_desired: topics.config_desired(),
        actionables,
    }));
    let client = EspMqttClient::new_cb(&url, &config, move |event| on_event(context, event))
        .map_err(MqttError::Client)?;
    // SAFETY: the client is live, `on_data` has the signature of an event handler, and `context` is never freed.
    match esp!(unsafe {
        esp_mqtt_client_register_event(
            client.handle(),
            esp_mqtt_event_id_t_MQTT_EVENT_DATA,
            Some(on_data),
            core::ptr::from_ref(context).cast_mut().cast(),
        )
    }) {
        Ok(()) => shared.reply_handler_ready.store(true, Ordering::Release),
        // `on_event` keeps taking the commands.
        Err(e) => log::warn!("commands will get no result: registering their handler failed: {e}"),
    }

    let identity = meta::identity(topics.device_id(), identity);
    let thread_topics = topics.clone();
    // The JoinHandle is dropped because the thread never returns, and a panic in it restarts the whole device (the target aborts on panic).
    // TODO: show that restart to the user. Runtime faults are parked for now (see section 11 of `docs/superpowers/specs/2026-12-11-fak-esp-design.md`).
    std::thread::Builder::new()
        .stack_size(6144)
        .spawn(move || mqtt_thread(client, &thread_topics, actionables, identity, shared))
        .map_err(MqttError::Thread)?;

    Ok(MqttHandle {
        shared,
        actionables,
    })
}

/// Describes the gauges on `meta/capabilities`, and then queues the latest reading of each one every `interval`.
/// Gauges with no reading yet are skipped, so the retained message is never overwritten.
///
/// It ends at once if two gauges have the same name, because both would publish on the same topic.
/// The device then shows `E-82`, so the mistake is seen the first time it runs.
pub async fn publish_loop(gauges: &[&dyn Gauge], mqtt: &MqttHandle, interval: PublishInterval) {
    if let Some(name) = gauge::repeated_name(gauges) {
        log::error!("two gauges are called {name}");
        return;
    }
    // Built from the same gauges and interval that the loop uses, so the document can't say something else.
    mqtt.shared.capabilities.signal(meta::capabilities(
        gauges,
        interval.secs(),
        interval.expiry_s(),
        mqtt.actionables,
    ));
    let mut ticker = Ticker::every(embassy_time::Duration::from_secs(interval.secs().into()));
    loop {
        ticker.next().await;
        for gauge in gauges {
            let Some(reading) = gauge.latest() else {
                continue;
            };
            mqtt.send_reading(
                gauge.name(),
                payload::reading(&reading),
                interval.expiry_s(),
            );
        }
    }
}

/// The longest the MQTT thread waits before it tries again what failed. Any other message makes it try sooner.
const RETRY_DELAY: embassy_time::Duration = embassy_time::Duration::from_secs(1);

/// The client, and the properties that go with each message.
struct Publisher {
    client: EspMqttClient<'static>,
    /// Empty properties, leaked because esp-mqtt can keep the pointer.
    no_props: &'static esp_mqtt5_publish_property_config_t,
}

impl Publisher {
    /// Publishes `payload` on `topic` with `props`.
    fn publish(
        &mut self,
        topic: &str,
        qos: QoS,
        retain: bool,
        payload: &str,
        props: &esp_mqtt5_publish_property_config_t,
    ) -> Result<(), EspError> {
        self.set_props(props)?;
        let published = self
            .client
            .publish(topic, qos, retain, payload.as_bytes())
            .map(|_| ());
        // esp-mqtt forgets the pointer only once it has built the message, and `props` can live less than the client.
        // So a publish that fails early must not leave it there.
        let cleared = self.set_props(self.no_props);
        published.and(cleared)
    }

    /// Publishes a message that never expires.
    fn publish_lasting(
        &mut self,
        topic: &str,
        qos: QoS,
        retain: bool,
        payload: &str,
    ) -> Result<(), EspError> {
        self.publish(topic, qos, retain, payload, self.no_props)
    }

    /// Gives esp-mqtt the properties of the next message.
    fn set_props(&self, props: &esp_mqtt5_publish_property_config_t) -> Result<(), EspError> {
        // SAFETY: `client.handle()` is the live client, and only the MQTT thread publishes with it.
        // esp-mqtt stores the pointer without copying it, and reads it only while it builds the next message.
        // `publish` replaces it with the leaked `no_props` before `props` can be freed.
        esp!(unsafe { esp_mqtt5_client_set_publish_property(self.client.handle(), props) })
    }
}

/// What the device sends after every connection, apart from the states of its switches.
#[derive(Debug, Clone, Copy)]
enum Opening {
    Subscriptions,
    Online,
    Identity,
    Capabilities,
}

impl Opening {
    /// Every one, in the order they go out.
    /// The subscriptions go before `online`: the broker drops a command that someone sends on seeing `online` if nobody is subscribed to it yet.
    const ALL: [Self; 4] = [
        Self::Subscriptions,
        Self::Online,
        Self::Identity,
        Self::Capabilities,
    ];
}

/// The documents and topics that the MQTT thread sends after every connection.
struct Description<'a> {
    topics: &'a Topics,
    subscriptions: Vec<(String, SubscribeProps)>,
    identity: String,
    /// `None` until `publish_loop` starts.
    capabilities: Option<String>,
}

/// The thread that handles every interaction with the MQTT broker.
fn mqtt_thread(
    client: EspMqttClient<'static>,
    topics: &Topics,
    actionables: Actionables,
    identity: String,
    shared: &Shared,
) -> ! {
    let config_reported = topics.config_reported();
    let metrics_topic = topics.metrics();
    let mut publisher = Publisher {
        client,
        no_props: Box::leak(Box::default()),
    };
    let mut description = Description {
        topics,
        subscriptions: subscriptions(topics, actionables),
        identity,
        capabilities: None,
    };
    let mut owed: Vec<Opening> = Vec::new();

    loop {
        let all_sent = !shared.link_up.load(Ordering::Relaxed)
            || send_owed(&mut publisher, &mut owed, &description, shared);
        let retry = async {
            if all_sent {
                core::future::pending::<()>().await;
            }
            Timer::after(RETRY_DELAY).await;
        };
        // `select` polls in order, so what the device owes goes out before the queues.
        // That is why a `state` leaves before the `result` of the same command.
        let owes_more = select(
            select(shared.session_started.wait(), shared.state_changed.wait()),
            retry,
        );
        match block_on(select6(
            owes_more,
            shared.capabilities.wait(),
            shared.results.receive(),
            shared.report.wait(),
            shared.readings.receive(),
            shared.metrics.wait(),
        )) {
            Either6::First(Either::First(Either::First(()))) => {
                owed = Opening::ALL.to_vec();
                if description.capabilities.is_none() {
                    // `publish_loop` didn't start yet, and its document makes the device owe it.
                    owed.retain(|opening| !matches!(opening, Opening::Capabilities));
                }
                for reported in lock(&shared.states).iter_mut() {
                    reported.owed = true;
                }
            }
            // A new state or the retry: the next turn of the loop sends what is owed.
            Either6::First(_) => {}
            Either6::Second(document) => {
                description.capabilities = Some(document);
                // It can already be owed, if the device connected a moment ago.
                owed.retain(|opening| !matches!(opening, Opening::Capabilities));
                owed.push(Opening::Capabilities);
            }
            Either6::Third(result) => send_result(&mut publisher, topics, &result),
            Either6::Fourth(document) => {
                match publisher.publish_lasting(&config_reported, QoS::AtLeastOnce, true, &document)
                {
                    Ok(()) => log::info!("queued the configuration in use"),
                    Err(e) => log::warn!("publishing the configuration in use failed: {e:#}"),
                }
                diagnostics::log_memory("MQTT");
            }
            Either6::Fifth(reading) => send_reading(&mut publisher, topics, &reading),
            Either6::Sixth(document) => {
                // QoS 0, because late metrics are worth nothing. Offline, esp-mqtt refuses them.
                match publisher.publish_lasting(&metrics_topic, QoS::AtMostOnce, false, &document) {
                    Ok(()) => log::info!("sent the metrics"),
                    Err(e) => log::warn!("sending the metrics failed: {e:#}"),
                }
            }
        }
    }
}

fn send_result(publisher: &mut Publisher, topics: &Topics, result: &QueuedResult) {
    let correlation = &result.reply_to.correlation;
    let props = esp_mqtt5_publish_property_config_t {
        correlation_data: correlation.as_ptr().cast(),
        // It fits: the device keeps at most `MAX_CORRELATION_BYTES`.
        correlation_data_len: u16::try_from(correlation.len()).unwrap_or(0),
        ..Default::default()
    };
    let name = result.actionable;
    match publisher.publish(
        &topics.result(name),
        QoS::AtLeastOnce,
        false,
        &result.payload,
        &props,
    ) {
        Ok(()) => log::info!("queued the result of {name}"),
        Err(e) => log::warn!("publishing the result of {name} failed: {e:#}"),
    }
}

fn send_reading(publisher: &mut Publisher, topics: &Topics, reading: &QueuedReading) {
    let props = esp_mqtt5_publish_property_config_t {
        message_expiry_interval: reading.expiry_s,
        ..Default::default()
    };
    let name = reading.name;
    match publisher.publish(
        &topics.reading(name),
        QoS::AtLeastOnce,
        true,
        &reading.payload,
        &props,
    ) {
        Ok(()) => log::info!("queued reading of {name}"),
        Err(e) => log::warn!("publishing reading of {name} failed: {e:#}"),
    }
}

/// Sends in order what the device still owes on this connection, and returns whether nothing is left.
///
/// It stops at the first one that fails, and the next call starts there.
/// Going on would break the order: after a connection drops, esp-mqtt still accepts `online`, and sends it by itself on the next one.
fn send_owed(
    publisher: &mut Publisher,
    owed: &mut Vec<Opening>,
    description: &Description<'_>,
    shared: &Shared,
) -> bool {
    // The states go before `online`, so nobody sees a device that is back with the state it had before.
    if !send_states(publisher, description.topics, shared) {
        return false;
    }
    while let Some(opening) = owed.first().copied() {
        let sent = send_opening(publisher, opening, description);
        if still_owed(&format!("{opening:?}"), sent) {
            return false;
        }
        owed.remove(0);
    }
    true
}

fn send_opening(
    publisher: &mut Publisher,
    opening: Opening,
    description: &Description<'_>,
) -> Result<(), EspError> {
    let topics = description.topics;
    let mut publish = |topic: &str, payload: &str| {
        publisher.publish_lasting(topic, QoS::AtLeastOnce, true, payload)
    };
    match opening {
        Opening::Online => publish(&topics.availability(), &payload::online(sntp::unix_secs())),
        // The session is persistent, but a broker restarted without persistence forgets it.
        // Subscribing on every connection covers that.
        Opening::Subscriptions => subscribe_all(&mut publisher.client, &description.subscriptions),
        Opening::Identity => publish(&topics.identity(), &description.identity),
        // It is owed only once there is a document.
        Opening::Capabilities => description
            .capabilities
            .as_ref()
            .map_or(Ok(()), |document| publish(&topics.capabilities(), document)),
    }
}

/// Sends each switch state that the broker doesn't have yet, and returns whether none is left.
///
/// It uses `QoS` 0 on purpose.
/// esp-mqtt sends an unacknowledged message again after 1 s and after a reconnection, so with `QoS` 1 an old `on` could arrive after a newer `off` and stay retained.
/// With `QoS` 0 nothing is sent again, TCP keeps the order, and every connection starts with the current states.
fn send_states(publisher: &mut Publisher, topics: &Topics, shared: &Shared) -> bool {
    let mut all_sent = true;
    let count = lock(&shared.states).len();
    for index in 0..count {
        // The lock is released before publishing, because a failed write calls the event handlers on this thread.
        let next = lock(&shared.states)
            .get_mut(index)
            .filter(|reported| reported.owed)
            .map(|reported| {
                reported.owed = false;
                (reported.actionable, reported.payload.clone())
            });
        let Some((name, payload)) = next else {
            continue;
        };
        let sent = publisher.publish_lasting(&topics.state(name), QoS::AtMostOnce, true, &payload);
        if still_owed("a switch state", sent) {
            all_sent = false;
            if let Some(reported) = lock(&shared.states).get_mut(index) {
                reported.owed = true;
            }
        }
    }
    all_sent
}

/// Logs how sending `what` went, and returns whether the device still owes it.
fn still_owed(what: &str, sent: Result<(), EspError>) -> bool {
    match sent {
        Ok(()) => {
            log::info!("queued {what}");
            false
        }
        Err(e) => {
            log::warn!("sending {what} failed, trying again within 1 s: {e}");
            true
        }
    }
}

/// The topics the device listens to, each with its properties.
fn subscriptions(topics: &Topics, actionables: Actionables) -> Vec<(String, SubscribeProps)> {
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
    let commands = actionables
        .switches()
        .iter()
        .map(|switch| (topics.command(switch.id), command_props));
    std::iter::once((topics.config_desired(), desired_props))
        .chain(commands)
        .collect()
}

/// The MQTT 5 properties of one subscription, leaked because esp-mqtt keeps the pointer.
type SubscribeProps = &'static esp_mqtt5_subscribe_property_config_t;

/// Subscribes to every topic with `QoS::AtLeastOnce`, each with its own properties.
/// It stops at the first one that fails, and names it in the log.
fn subscribe_all(
    client: &mut EspMqttClient<'static>,
    subscriptions: &[(String, SubscribeProps)],
) -> Result<(), EspError> {
    for (topic, props) in subscriptions {
        // SAFETY: `client.handle()` is the live client, and only this thread calls it.
        // `props` is `'static` (leaked once, never mutated): esp-mqtt stores the pointer without copying it and reads it on the next subscribe, so it has to outlive the call.
        // It only reads through it, and clears the pointer after that subscribe, so it is set before every one.
        esp!(unsafe { esp_mqtt5_client_set_subscribe_property(client.handle(), *props) })
            .and_then(|()| client.subscribe(topic, QoS::AtLeastOnce))
            .inspect_err(|e| log::warn!("subscribing to {topic} failed: {e}"))?;
    }
    Ok(())
}

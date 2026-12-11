# MQTT integration design

Status: approved by the project owner on 2026-10-17, after three
independent reviews and two more on later additions. Implementation plan:
`docs/superpowers/plans/2026-10-17-mqtt-integration.md`.

Depends on the [workspace split](2026-10-17-workspace-split-design.md), which
is implemented first. Pure logic in this design goes in the `fak-core` crate,
where its tests run on the development machine.

Added after the three reviews, and reviewed once since (no blockers, fixes
applied): [section 6](#6-errors-and-logging), the `fak_core::link` block in
section 2, the `fak-core` notes in section 3, and the section 4 revisions
(`fak-core/src/moisture.rs`, the tests, and `fak_core::readout`).

Revised on 2026-11-15, decided by the owner after an evaluation of this
spec against the locked sources, reviewed once independently (no blockers,
findings applied), approved by the owner on 2026-11-15: the WiFi
monitor retries on every check (section 2), `display_loop` skips unchanged
redraws and `MoistureGauge::millivolts` is gone (section 4), CI writes its
own `cfg.toml` (section 5), and section 8 gains item 12. The same day, the
display gained error codes for setup failures: `fak_core::fault` and
`Readout::Fault` (section 4), the display-first boot sequence with
`setup_network` (section 5), and the changes that follow in sections 1, 6,
and 8 (items 5 and 6).

Revised on 2026-11-16 by the owner while implementing Task 5: the sensor's
refresh interval and `display_loop`'s tick are 100 ms instead of 500 ms
(section 4 and the boot sequence in section 5).

Revised on 2026-11-18 by the owner while implementing Task 7, after a code
review: `toml_cfg` is gone. `build.rs` is the only reader of `cfg.toml`. It
checks the file with `serde` and `toml` and passes each value to the
compiler with `cargo::rustc-env`, and `src/config.rs` reads them with
`env!` (section 5, "Configuration" and "Build configuration"; sections 3
and 5 read `config::*` instead of the macro's constant).

Revised on 2026-11-06, reviewed twice (findings applied), and implemented in
`fak-core` (commit `5e87c5a`): the display rule in section 4 became
display-independent.
Changed parts: the `readout` tests bullet, `fak-core/src/readout.rs` (`Readout<N>`,
the `NumericScreen` trait, `FOUR_DIGITS`, `readout_for`), `src/display.rs` (the
`Draw` trait, `TM1637Screen`, generic `display_loop`), the display lines of
the section 5 boot sequence, and section 8 items 4 and 5. The earlier review
of `fak_core::readout` mentioned above covered the replaced `shown_value`
version.

This document describes how the `lector-humedad` firmware (ESP32-C3 Super Mini,
target `riscv32imc-esp-espidf`) connects to WiFi and publishes moisture
readings to the `fak` MQTT broker.

Sources this design follows:

- `fak-docs/docs/mqtt/conexion.md`: MQTT5 connection parameters.
- `fak-docs/docs/mqtt/organizacion-topicos.md`: topic layout and payloads.
- `fak-docs/docs/mqtt/acl.md`: broker ACL, where the username is the device ID.
- `fak-supporting`: Mosquitto broker (port 1883, authentication required) and
  TimescaleDB.
- `std-training/common/lib/wifi` (commit `f2223b5`) and
  `std-training/intro/http-client`: WiFi setup and configuration patterns.

Locked versions this design was checked against: `esp-idf-svc` 0.53.0,
`esp-idf-hal` 0.47.0, `esp-idf-sys` 0.38.1 (crates.io releases), ESP-IDF v6.1, `espressif/mqtt` 1.1.0, `embassy-time` 0.5.1, `embassy-sync`
0.8.0, `embassy-futures` 0.1.2.

Since ESP-IDF v6.0, the MQTT C library (esp-mqtt) is no longer part of
ESP-IDF. It's the separate `espressif/mqtt` component from Espressif's
component registry, with its own version (see
[Build configuration](#build-configuration)). Citations of esp-mqtt files
refer to its `v1.1.0` tag. The design was first checked against ESP-IDF
v5.5.3, which bundled esp-mqtt commit `6af4446`. Every behavior it relies on
is the same in `v1.1.0` except one: reaching the broker's inflight limit now
queues the message instead of failing the publish (see
[The MQTT thread](#the-mqtt-thread)).

Before moving to a newer `espressif/mqtt` version, re-check the
[`messageExpiry`](#messageexpiry) claims and the esp-mqtt list in
[section 7](#7-open-verification-items) against the new tag. The SAFETY
argument depends on esp-mqtt internals, such as when the property pointer is
cleared, and those now change on their own release cycle.

## 1. Scope

### Goal

Publish this board's moisture readings to the `fak` broker, following the
`fak/v1/devices/<device-id>/...` topic convention.

### In scope

- WiFi connectivity. The project has no networking today.
- Time synchronization over SNTP, so payloads carry a real timestamp.
- MQTT5 connection with authentication and a persistent session.
- `meta/availability` with an MQTT5 Last Will (online and offline states),
  republished as online after every reconnect.
- `readings/<name>` for each gauge on the board, published about
  every 60 seconds, retained, with a 180-second `messageExpiry`.
- A restart path for setup failures and prolonged WiFi loss.
- A `Gauge` trait that decouples sensors from MQTT.
- A redesign of the moisture sensor (types, calibration, self-refresh).
- The TM1637 display as a read-only consumer of a gauge.
- An error code on the display (`E-01` to `E-03`) when WiFi, SNTP, or MQTT
  setup fails.

### Out of scope

See [section 8](#8-deferred). In short: `meta/identity`,
`meta/capabilities`, `meta/metrics`, `actionables/*`, `config/*`, full WiFi
reconnection handling, and status indication hardware.

## 2. WiFi module (`src/wifi.rs`, new)

Adapted from `std-training/common/lib/wifi`. It's a module in this crate, not
a path dependency on `std-training`.

### `wifi::connect`

```rust
pub fn connect(
    ssid: &str,
    password: &str,
    modem: Modem<'static>,
    sysloop: EspSystemEventLoop,
) -> anyhow::Result<EspWifi<'static>>;
```

`Modem` comes from `esp_idf_svc::hal::modem`. `EspWifi::new` takes any
`M: WifiModemPeripheral`, which the HAL implements for `Modem<'_>`. The
`impl Peripheral<P = Modem>` parameter in `std-training` comes from an older
HAL version that had a `Peripheral` trait; this version doesn't.

It keeps the three fixes from `std-training` commit `f2223b5`, because this
project uses the same board:

- **NVS for radio calibration.** Pass `EspDefaultNvsPartition::take()` to
  `EspWifi::new()`, so the radio calibration data persists across reboots.
  Without it, `phy_init` logs "NVS has not been initialized" on every boot.
- **Reduced transmit power.** Call `esp_wifi_set_max_tx_power(30)` right after
  `wifi.start()`. The unit is 0.25 dBm, and the driver rounds the value down
  to a supported step: 30 falls in `[28, 33]`, which gives 28, so 7 dBm
  (`esp_wifi.h:1173-1174` in ESP-IDF v6.1). This works around
  the antenna design of ESP32-C3 Super Mini v1 boards. See
  <https://forum.arduino.cc/t/no-wifi-connect-with-esp32-c3-super-mini/1324046/24>.
- **Connection retries.** Up to 5 attempts, using `BlockingWifi` during setup.
  After each failure, call `disconnect()` and wait 500 ms. After the last
  failure, return the error.

`connect_wifi` (section 5) calls it once, during setup.

### `wifi::monitor`

```rust
pub async fn monitor(wifi: &mut EspWifi<'static>);
```

Every 5 seconds, checks `wifi.is_up()` (link and IP address). `is_connected()`
only checks the radio link, and a link without an IP address can't reach the
broker. `is_up()` returns `Result<bool>`; an `Err` counts as "down".

- While WiFi is down, it calls `wifi.connect()` on every check. That's the
  non-blocking `EspWifi` method, not `BlockingWifi`'s, so it doesn't stall the
  executor. Neither ESP-IDF nor `esp-idf-svc` reconnects a station
  automatically, and `esp_wifi_connect` makes a single attempt
  (`esp_wifi.h:483` in ESP-IDF v6.1). One call per drop would only recover if
  the access point were already back when that one attempt ran, so an access
  point reboot would always end in a restart.
- If WiFi is still down 3 minutes after the drop, it calls
  `restart::fail_and_restart`. The limit was 60 seconds at first. On the
  board, a router reboot kept WiFi down for about 72 seconds, so 60 seconds
  restarted the board on every router reboot.

The monitor takes `&mut EspWifi` because it's the only code that uses WiFi
after setup. It's named "monitor", not "watchdog", so it isn't confused with
ESP-IDF's task watchdog timer (`esp_idf_svc::hal::task::watchdog`).

The decision lives in `fak-core`, so it's testable without WiFi or real time:

```rust
// fak_core::link
/// How long the link may stay down before the board restarts.
pub const DOWN_LIMIT: core::time::Duration = core::time::Duration::from_mins(3);

#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Wait,
    Reconnect,
    Retry,
    Recovered,
    Restart,
}

#[derive(Debug, Default)]
pub struct LinkMonitor {
    down_since: Option<core::time::Duration>,
}

impl LinkMonitor {
    /// `now` is the time since boot.
    pub fn step(&mut self, is_up: bool, now: core::time::Duration) -> Action;
}
```

| `is_up` | `down_since` before | Result | `down_since` after |
|---|---|---|---|
| `true` | `None` | `Wait` | `None` |
| `true` | `Some(_)` | `Recovered` | `None` |
| `false` | `None` | `Reconnect` | `Some(now)` |
| `false` | `Some(t)`, `now - t` < `DOWN_LIMIT` | `Retry` | unchanged |
| `false` | `Some(t)`, `now - t` ≥ `DOWN_LIMIT` | `Restart` | unchanged |

- The elapsed time is `now.saturating_sub(t)`. Plain `-` on a `Duration`
  panics if the result would be negative. That can't happen with a clock that
  only moves forward, but `saturating_sub` returns zero instead, so a clock
  oddity can't reboot the board.
- `Action` derives `Debug` and `PartialEq` because the tests compare results
  with `assert_eq!`, which needs both.
- `#[must_use]` on `Action` makes the compiler warn about a call like
  `monitor.step(..);` whose result is ignored. Pedantic's
  `must_use_candidate` doesn't cover this, because it skips `&mut self`
  methods.
- `DOWN_LIMIT` is the one place the 3 minutes is written. The code and the
  tests both use it, so changing it can't leave a test checking the old
  value.

The async `monitor` only reads `is_up()` and the clock, calls `step`, and acts
on the result:

- `Reconnect` (the first check of a drop): logs a warning, then calls
  `wifi.connect()`. If that call itself returns `Err`, it logs the error as a
  warning and carries on.
- `Retry` (every later check while still down): calls `wifi.connect()` again.
  An `Err` here is logged at `debug` only. On the board (Task 10, Step 7),
  every retry call returned `Ok` while the access point was off: the call
  only starts an attempt, and a missing access point arrives later as an
  event. The `debug` line stays for the case that wasn't seen, and a
  warning every 5 seconds would break the "log changes, not repetitions"
  rule. `Reconnect` and `Retry` are separate results so that `step`, which
  is tested, tells the first check of a drop from the later ones, and the
  firmware needs no flag of its own.
- Both skip the `wifi.connect()` call when `wifi.is_connected()` returns
  `Ok(true)`. `is_up()` is link plus IP address (`esp-idf-svc`
  `src/wifi.rs:1696-1710`), so "down" includes a station that is already
  associated and waiting for DHCP. ESP-IDF says to disconnect before calling
  `esp_wifi_connect` on a connected station (`esp_wifi.h:479`), and what the
  call does otherwise is inside the closed-source WiFi library. Skipping it
  avoids depending on that. An `Err` from `is_connected()` counts as not
  connected.
- Checked on the board: the WiFi library prints no line of its own on each
  retry. Its tag (`wifi`) stayed silent from the drop until the access point
  came back, so `logging::init` doesn't lower that tag's level.
- Not checked on the board: whether the display keeps updating while WiFi is
  down. It should, because `connect()` returns at once and the monitor
  spends the rest of each check in `Timer::after`.
- `Recovered`: logs at `info`.
- `Restart`: calls `fail_and_restart` with an error saying how long WiFi was
  down (`DOWN_LIMIT` in seconds).

Tests cover each row of the table, including 1 ms under `DOWN_LIMIT`
(`Retry`) and exactly `DOWN_LIMIT` (`Restart`), and a recovery followed by a new drop, which must
return `Reconnect` again. `now` is a `core::time::Duration`, because
`fak-core` doesn't depend on `embassy-time`. The firmware converts with
`core::time::Duration::from_millis(Instant::now().as_millis())`.

## 3. MQTT module (`src/mqtt.rs`, new)

`mqtt.rs` knows the `Gauge` trait and the `fak/v1` topic layout. It
doesn't know about moisture or any other sensor type.

The pure parts live in `fak-core`: the device ID and topic builders in
`fak_core::topics`, and JSON formatting in `fak_core::payload`. `mqtt.rs`
holds the parts that need ESP-IDF: the client, its thread, and its callback.

### Overview: a dedicated MQTT thread

All MQTT client calls happen on one dedicated `std::thread`, the **MQTT
thread**. The async side (our `block_on` executor) never calls the MQTT
client. It hands work to the MQTT thread through two module-level statics in
`mqtt.rs`, one per kind of work:

- `READINGS`, a bounded `embassy-sync` `Channel` of 8: the executor queues
  readings in it.
- `ONLINE_REQUESTED`, an `embassy-sync` `Signal`: the event callback sets it
  on every `Connected`.

`online` gets its own `Signal` because it's a state, not a stream of events:
three `Connected` events in a row need one `online`, not three. A `Signal`
holds at most one pending value and `signal()` can't fail, so a full
`READINGS` can never stop the board from marking itself online.

```mermaid
flowchart LR
    subgraph exec["Our executor thread"]
        PL["publish_loop"]
    end
    CH[["READINGS<br/>Channel, 8"]]
    SIG(["ONLINE_REQUESTED<br/>Signal"])
    subgraph mqtt["MQTT thread"]
        PUB["select, set property,<br/>blocking publish"]
    end
    subgraph idf["esp-mqtt's task"]
        NET["network, reconnects"]
        CB["event callback"]
    end

    PL -- "try_send(reading)" --> CH
    CB -- "signal(())" --> SIG
    SIG -- "wait(), first" --> PUB
    CH -- "receive()" --> PUB
    PUB -. "client calls wait on the API lock" .-> NET
    NET -- "Connected event" --> CB
```

Why a dedicated thread:

- esp-mqtt's task holds the client's API lock while it reconnects
  (`mqtt_client.c:1982`): DNS, the TCP connection, and waiting for the
  broker's CONNACK. DNS (`esp-tls/esp_tls.c:247`) has no timeout the caller
  can set, but lwIP gives up after about 7 seconds per configured DNS server
  (four tries, `dns.c:1183-1210`). The TCP connection and the CONNACK are
  each limited by `network_timeout` (`mqtt_client.c:2029-2041`). Every client call, including
  `esp_mqtt5_client_set_publish_property`, waits for that lock. If our executor
  made those calls, a reconnect attempt would freeze the sensor, the display,
  and the WiFi monitor. On the MQTT thread, only that thread waits.
- `messageExpiry` needs a C function that `EspAsyncMqttClient` can't reach
  (see [`messageExpiry`](#messageexpiry)). The MQTT thread uses the blocking
  `EspMqttClient`, which exposes the raw handle.
- Only the MQTT thread owns the client, so "nothing else publishes" is
  guaranteed by ownership, not by convention.

`EspMqttClient` is `Send` (`esp-idf-svc` `src/mqtt/client.rs:788`), so it can
move into the thread.

### Device ID

```rust
// fak_core::topics
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceId(String); // private field: from_mac is the only constructor

impl DeviceId {
    pub fn from_mac(mac: [u8; 6]) -> Self;
    pub fn as_str(&self) -> &str;
}

// impl fmt::Display: writes the ID as is, so `{device_id}` works in format strings
```

`from_mac` formats the WiFi station MAC address as lowercase hex with no
separators, for example `a0b7653f1c22`. The MAC comes from
`wifi.get_mac(WifiDeviceId::Sta)?` after WiFi starts. Keeping it a pure
function makes it unit-testable on the development machine.

`DeviceId` is a *newtype*: a struct with one field that gives a `String` its
own type. Two things follow:

- Its field is private, so every `DeviceId` was built by `from_mac` and has
  the format below.
- Functions that take a device ID ask for `&DeviceId`, not `&str`. Swapping
  it with another string argument, such as the broker host or a reading ID,
  is a type error instead of a bug found on the board.

Only the device ID gets a newtype, because it's the one string whose format
matters:

- The device ID is also the MQTT username, because `acl.md` uses `%u` (the
  username) as the device ID.
- A `:` would break the Mosquitto password file, whose lines are
  `username:hash`.
- Mosquitto's `%u` ACL substitution rejects usernames containing `+`, `#`, or
  `/`.

The firmware logs the device ID at boot.

### Topics

```rust
// fak_core::topics
pub fn availability_topic(device_id: &DeviceId) -> String; // fak/v1/devices/<device-id>/meta/availability
pub fn reading_topic(device_id: &DeviceId, name: &str) -> String; // fak/v1/devices/<device-id>/readings/<name>
```

### Client configuration

`MqttClientConfiguration` values, matching `conexion.md`. The duration fields
here are `core::time::Duration`, not `embassy_time::Duration`.

| Setting | Value | Reason |
|---|---|---|
| `protocol_version` | `Some(MqttProtocolVersion::V5)` | `protocolVersion: 5` |
| `client_id` | `Some(device_id.as_str())` | Without a client ID, esp-mqtt sends an empty one and the broker can't resume the session. |
| `disable_clean_session` | `true` | `cleanStart: false` |
| `keep_alive_interval` | `Some(core::time::Duration::from_secs(30))` | The default becomes 120 s, so the broker would take 1.5 × 120 s to notice a dead board, plus the will delay. |
| `lwt` | availability topic, `fak_core::payload::OFFLINE`, QoS 1, retained | `Will` |
| `username` | device ID | ACL `%u` |
| `password` | `config::MQTT_PASSWORD` | |
| `mqtt5_connection_property` | see below | |

```rust
mqtt5_connection_property: Some(Mqtt5ConnectionPropertyConfig {
    session_expiry_interval: Some(300), // sessionExpiryInterval: 300
    will_delay_interval: Some(60),      // willDelayInterval: 60
    ..Default::default()
}),
```

`outbox_limit` is deliberately not set. Its unit is bytes, and exceeding it
makes the C publish return early (`mqtt_client.c:2606-2611`), which is one of
the paths in [`messageExpiry`](#messageexpiry). The outbox can't grow without
bound anyway: esp-mqtt expires queued messages after
`CONFIG_MQTT_OUTBOX_EXPIRED_TIMEOUT_MS` (30 s, adjustable only when
`MQTT_USE_CUSTOM_CONFIG` is enabled). So during an outage
longer than 30 seconds, queued QoS 1 readings are dropped. That's acceptable,
because a newer reading replaces them once the board reconnects.

Broker URL: `mqtt://<host>:<port>`, where the port comes from the optional
`mqtt_port` key of `cfg.toml` (default 1883).

### `mqtt::start`

```rust
// Module-level statics in mqtt.rs, shared by the executor, the callback, and the MQTT thread.
static CONNECTED: Signal<CriticalSectionRawMutex, ()> = Signal::new();        // read by wait_connected
static ONLINE_REQUESTED: Signal<CriticalSectionRawMutex, ()> = Signal::new(); // read by the MQTT thread
static READINGS: Channel<CriticalSectionRawMutex, QueuedReading, 8> = Channel::new();

pub struct MqttHandle {
    _private: (), // only start() can build one
}

impl MqttHandle {
    /// Queues a reading. If `READINGS` is full, logs a warning and drops it.
    fn send_reading(&self, name: &'static str, payload: String);
}

pub fn start(device_id: &DeviceId, host: &str, port: u16, password: &str) -> anyhow::Result<MqttHandle>;
```

1. Creates the client with `EspMqttClient::new_cb(&url, &config, on_event)`.
   `on_event` is a plain `fn`: it captures nothing, because everything it
   touches is a `static`.
2. Spawns the MQTT thread with
   `std::thread::Builder::new().stack_size(6144)`, moving the client and a
   copy of the device ID into it. The thread is never joined.
3. Returns an `MqttHandle`.

`MqttHandle` holds no data. It exists as proof that `start` ran: its only
field is private, so code outside `mqtt.rs` can't build one, and
`send_reading` can't be called before the client exists. It also keeps
`QueuedReading` private to `mqtt.rs`, so the "full channel means drop and
warn" policy lives in one method.

`CriticalSectionRawMutex` is a real cross-task lock on ESP-IDF, so all three
statics are safe to use from the executor, esp-mqtt's task, and the MQTT
thread.

Stack and priority:

- 6144 bytes matches ESP-IDF's own MQTT task, which does the same kind of work
  (`mqtt_config.h:50-53`). The callback can also run on this thread (see
  [the event callback](#the-event-callback)), so its frames count too. Check
  the high-water mark on the board and adjust.
- `Builder::stack_size` overrides `CONFIG_PTHREAD_TASK_STACK_SIZE_DEFAULT`
  (`pthread.c:366`).
- The thread gets the pthread default priority, 5 (`pthread/Kconfig:6`). That's
  the same as esp-mqtt's task and higher than the main task (1). That's
  fine, because the thread is blocked in `block_on`, waiting for a FreeRTOS
  task notification, almost all the time.

`new_cb` starts the client immediately (`client.rs:589`), so `Connected` can
arrive before `new_cb` returns, before the thread exists, and before setup
calls `wait_connected`. Nothing is lost: a `Signal` keeps its value until
`wait()` takes it, so both `CONNECTED` and `ONLINE_REQUESTED` are still set
when their readers start waiting.

```rust
struct QueuedReading {
    name: &'static str,
    payload: String,
}
```

A queued reading carries owned data (`String`), because it crosses threads.

### The event callback

`new_cb` requires `F: FnMut(EspMqttEvent) + Send + 'static`. The client's
event loop has no task of its own (`mqtt_client.c:1045-1049`), so the callback
runs on whichever task fires the event, always with the client's API lock
held:

- usually esp-mqtt's task;
- **the MQTT thread itself**, when one of its publishes fails to write to the
  socket: the C publish calls `esp_mqtt_abort_connection`
  (`mqtt_client.c:2652-2653`), which fires `Disconnected` right there.

Both paths go through `esp_mqtt_dispatch_event`, which posts the event and
runs the handlers immediately on the calling task (`mqtt_client.c:1267-1275`).
`CONFIG_MQTT_EVENT_QUEUE_SIZE` only queues custom events posted with
`esp_mqtt_dispatch_custom_event`, which this design doesn't use.

The API lock is a recursive mutex held on both paths, so the callback is never
called from two tasks at once. But it means the callback must never block and
must never call the client. A blocking wait inside the callback keeps the
lock held, and the MQTT thread, which needs that lock for every publish, can
end up waiting on the callback while the callback waits on the MQTT thread.
It only does three things, none of which can block:

```rust
fn on_event(event: EspMqttEvent<'_>) {
    match event.payload() {
        EventPayload::Connected(_) => {
            CONNECTED.signal(());        // for wait_connected
            ONLINE_REQUESTED.signal(()); // for the MQTT thread
        }
        EventPayload::Disconnected => log::warn!("MQTT disconnected"),
        EventPayload::Error(_) => log::error!("MQTT error (see esp-mqtt log above)"),
        _ => {}
    }
}
```

- **`Signal`** (`embassy-sync`) is a single thread-safe "this happened"
  flag, where the latest signal wins. `signal()` never blocks and never
  fails. Each `Signal` has one reader: `CONNECTED` is read by
  `wait_connected`, `ONLINE_REQUESTED` by the MQTT thread. Two readers on one
  `Signal` would steal each other's value, which is why there are two.
- **The callback never touches `READINGS`.** Only the executor writes to it,
  so a full channel can't affect `online`.
- **`Online` on every `Connected`** means the board is marked online after
  every reconnect, including the first one at boot. A board marked offline by
  its Last Will during an outage gets marked online again.
- **Errors:** `EventPayload::Error` always carries a placeholder `ESP_FAIL`
  (`client.rs:1089`, marked `TODO` upstream), so it says nothing useful. The
  real reason, such as "bad username or password" (`mqtt_client.c:973`) or an
  MQTT5 reason code, is logged by the C library itself. The Rust log line is
  only a marker next to it. esp-mqtt 1.1.0 also puts the reason code in the
  event (`reason_code`, `mqtt_client.h:235`), but `esp-idf-svc` 0.53.0
  doesn't expose it.

This avoids the boot deadlock found in the first review. The built-in
`EspAsyncMqttConnection` hands each event over with `Channel::share`
(`src/private/zerocopy.rs`), which blocks esp-mqtt's task until the
receiver calls `next()`. This design doesn't use `EspAsyncMqttConnection`.

### Waiting for the first connection

```rust
pub fn wait_connected(timeout: embassy_time::Duration) -> anyhow::Result<()>;
```

During setup: `block_on(with_timeout(timeout, CONNECTED.wait()))`. If no
`Connected` arrives within 30 seconds, it returns an error, and setup ends in
`fail_and_restart`. `embassy_time::TimeoutError` doesn't implement
`std::error::Error`, so `?` can't convert it; use
`.map_err(|_| anyhow::anyhow!("MQTT connect timeout"))`.

Without this, wrong credentials or an unreachable broker would leave the
client retrying silently forever: the board would look fine and never send
anything.

### The MQTT thread

```rust
use esp_idf_svc::handle::RawHandle; // for client.handle()

use embassy_futures::select::{select, Either};
use esp_idf_svc::hal::task::block_on;

fn mqtt_thread(mut client: EspMqttClient<'static>, device_id: DeviceId) -> ! {
    // Built once: it never changes. Reading topics are built per publish.
    let availability_topic = fak_core::topics::availability_topic(&device_id);
    // Leaked once at startup: `&'static`, so the compiler checks they outlive every use.
    let reading_props: &'static esp_mqtt5_publish_property_config_t =
        Box::leak(Box::new(esp_mqtt5_publish_property_config_t {
            message_expiry_interval: 180,
            ..Default::default()
        }));
    let online_props: &'static esp_mqtt5_publish_property_config_t =
        Box::leak(Box::new(Default::default())); // expiry 0: not sent

    loop {
        // ONLINE_REQUESTED goes first: select polls its first future first.
        match block_on(select(ONLINE_REQUESTED.wait(), READINGS.receive())) {
            Either::First(()) => {
                // set online_props; on Err, log and skip; else publish
                // fak_core::payload::online(ts) to availability_topic
            }
            Either::Second(QueuedReading { name, payload }) => {
                // set reading_props; on Err, log and skip; else publish to reading_topic(...)
            }
        }
    }
}
```

How the wait works:

- `block_on` (`esp-idf-hal` `task.rs:231-255`) polls the `select` future,
  and when it's pending, puts the thread to sleep on a FreeRTOS task
  notification. The waker it hands out notifies this thread's task
  (`task.rs:950-954`), so `signal()` from esp-mqtt's task or `try_send` from
  the executor wakes it. One task notifying another is ordinary FreeRTOS use.
- `select` (`embassy-futures` `select.rs:62-68`) polls its first future
  before its second. When both are ready, as after a reconnect with readings
  queued, `online` goes out first.
- Dropping the losing future loses nothing. `Signal::wait` is documented as
  cancel-safe, and `Channel::receive` only removes a reading when it returns
  `Ready` (`embassy-sync` `channel.rs:737-747`).
- The `Notifier` behind the waker holds the thread's task handle and must not
  outlive the thread (`task.rs:915-920`). The thread returns `!`, so it never
  ends.
- No `Err` arm: unlike `std::sync::mpsc`, neither a `Signal` nor a `Channel`
  can be disconnected.

Every publish is QoS 1 and retained. The `online` payload takes `ts` from
`SystemTime::now()` when it's published.

- **If the setter fails, the publish is skipped.** The setter only fails when
  the protocol isn't MQTT5 or the topic alias is too large
  (`mqtt5_client.c:513-526`), both practically impossible here. But publishing
  anyway would use the leftover pointer: an `online` message could go out with
  the 180-second expiry and vanish from the broker after 3 minutes. The thread
  returns `!`, so it can't use `?`: it logs the error and skips that publish.
- **Publishing while disconnected isn't an error.** With the default
  `CONFIG_MQTT_SKIP_PUBLISH_IF_DISCONNECTED=n`, a QoS 1 publish while
  disconnected builds the packet (using and clearing the property pointer),
  queues it in the outbox, and returns `Ok` (`mqtt_client.c:2613-2633`). It's
  resent after reconnecting, or dropped once it's older than 30 seconds.
- **Reaching the broker's inflight limit isn't an error either.** An MQTT5
  broker announces how many unacknowledged QoS 1 messages it accepts at once
  (Receive Maximum). When that many are in flight, a publish builds the
  packet (using and clearing the property pointer), queues it in the outbox,
  and returns `Ok` without sending it yet (`mqtt_client.c:2637-2643`, new in
  esp-mqtt `v1.1.0`). esp-mqtt's task sends it once the broker acknowledges
  an earlier message (`mqtt_client.c:2079-2108`), or drops it once it's older
  than 30 seconds (`mqtt_client.c:1920-1940`). At one reading a minute this
  should practically never happen. Before `v1.1.0`, the same limit made the
  publish fail early and left the property pointer in place, which the
  setter-before-every-publish rule already covered.
- **A failed socket write isn't a lost reading.** When connected, the C
  publish writes to the socket right away. If that write fails, it returns an
  error, but the QoS 1 message stays in the outbox and is resent after
  reconnecting. So it's logged as a warning.

### `messageExpiry`

`EspMqttClient::publish` takes only topic, QoS, retain, and payload. The
esp-mqtt C library adds per-message properties through
`esp_mqtt5_client_set_publish_property` (`mqtt5_client.h`). How it behaves
(`mqtt5_client.c:503-531`, `mqtt_client.c:2500-2633`):

- It stores a **pointer** to the caller's struct, not a copy, and the setter
  dereferences it, so `NULL` can't be used to clear it.
- A publish that builds a packet uses it and resets it to `NULL`.
- A publish that returns early (MQTT5 check failed, or outbox limit exceeded)
  or builds an empty message **leaves the pointer in place**.

Because the property belongs to the client, not to the message, the upstream
issue [esp-rs/esp-idf-svc#589](https://github.com/esp-rs/esp-idf-svc/issues/589)
calls this API unsafe for concurrent publishers.

The MQTT thread's rules make it sound:

- **Only the MQTT thread calls the client.** It owns the client, and the
  callback never touches it.
- **The property structs are `&'static`.** They're leaked once with
  `Box::leak` and never mutated, so a pointer left behind by an early return
  still points to valid memory, and the compiler checks the lifetime. Never
  pass an inline temporary like `&esp_mqtt5_publish_property_config_t { .. }`:
  it's dropped at the end of the statement, which leaves the pointer dangling.
- **The setter runs before every publish.** Each publish gets the right
  properties no matter what the previous one left behind. `online` gets
  `online_props` (expiry 0, which isn't encoded on the wire,
  `lib/mqtt5_msg.c:1096-1099`).
- **Nothing else reads the pointer.** The only reader is `make_publish`
  (`mqtt_client.c:2510`, cleared at `2514`), reached only through publish
  calls. Outbox resends reuse already-built packets, the will is built into
  the CONNECT packet, and `esp_mqtt_client_destroy` doesn't touch it
  (`mqtt5_client.c:392-405`).

Each of the two `unsafe` setter calls carries a SAFETY comment that names the
struct it passes. The reading call:

```rust
// SAFETY: only this thread calls the client. `reading_props` is &'static
// (leaked once, never mutated), so the pointer the C client keeps stays valid
// even if a publish returns early. We set it before every publish, so a
// leftover pointer is always overwritten first.
```

The `online` call has the same comment, with `online_props` in place of
`reading_props`.

The expiry is 180 seconds, as in `organizacion-topicos.md`: three publish
intervals, so one or two lost publishes don't make a working board's reading
disappear. When the board stops publishing, the broker deletes the retained
reading on its own, and consumers don't need their own staleness check.

### `mqtt::publish_loop`

```rust
pub async fn publish_loop(gauges: &[&dyn Gauge], mqtt: &MqttHandle);
```

Creates `Ticker::every(embassy_time::Duration::from_secs(60))` once, then on
every tick, for each gauge:

- If `latest()` returns `None`, skips it, so the retained message is never
  overwritten with a placeholder.
- Otherwise, formats the payload with `fak_core::payload::reading(&reading)`
  and calls `mqtt.send_reading(..)`.

A `Ticker` keeps a steady 60-second period, unlike a new `Timer` per loop.

The first tick comes one full period after the loop starts
(`Ticker::every` sets its first expiry to `now + 60 s`, `embassy-time`
`timer.rs:244-246`). So after boot, `online` is published right away and the
first reading about 60 seconds later. That's expected, not a bug.

`fak_core::payload` is the only place that formats JSON:

```rust
// fak_core::payload
pub const OFFLINE: &str = r#"{ "state": "offline" }"#; // the Last Will
pub fn online(ts: u64) -> String;                     // { "state": "online", "ts": <ts> }
pub fn reading(reading: &Reading) -> String;          // { "value": <value>, "ts": <ts> }
```

`Value::Integer` formats as a JSON number and `Value::Bool` as `true` or
`false`, so the output is always valid JSON. Tests check the exact strings for
each `Value` variant, including a negative integer.

### Manual broker setup

Before the board can connect, add its credentials to the Mosquitto password
file in `fak-supporting`, as described in that repository's `README.md`. Use
the device ID that the firmware logs at boot as the username.

## 4. `Gauge` trait, moisture sensor, and display

### `fak-core/src/gauge.rs` (new)

```rust
/// One of a small, closed set of value kinds. Adding a kind here makes the
/// compiler flag every `match` that needs updating.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    Integer(i32),
    Bool(bool),
}

impl From<u8> for Value {
    fn from(v: u8) -> Self {
        Value::Integer(i32::from(v))
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}

/// Exactly one message on `readings/<name>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub value: Value,
    /// Unix seconds, taken when the hardware was read.
    pub ts: u64,
}

/// The latest value of one measured quantity, published as
/// `readings/<name>`.
pub trait Gauge {
    fn name(&self) -> &'static str;
    /// `None` until the first successful read, or after a failed one.
    fn latest(&self) -> Option<Reading>;
}
```

Design notes:

- Gauges return plain domain data and know nothing about MQTT or JSON.
- Every implementor returns the same types, so `&dyn Gauge` works and one
  list holds every gauge on the board.
- `Integer(i32)` matches the chip's native word size. Only `From<u8>` and
  `From<bool>` exist today. A sensor that produces `u16` or `i16` adds a
  `From` impl. A `u32` source needs `i32::try_from`, because a `u32` can exceed
  `i32::MAX`.
- Alternatives considered and rejected: an associated type (`[&dyn Trait; N]`
  fails with E0191), a gauge that writes its own value to a `fmt::Write`
  (leaks the wire format into gauges), `serde` with `erased-serde` (adds
  dependencies, and "serializable" doesn't constrain the value's shape), and a
  visitor (more indirection for no gain at this size).

### Sensors and gauges

A **sensor** owns hardware and runs one `run()` loop. A **gauge** is the
shared latest value that everyone else reads. The sensor writes into its
gauges; nothing else touches the hardware. The term comes from metrics
systems like Prometheus, where a gauge holds a current value that its writer
overwrites and others read.

The moisture sensor is the simplest case: one sensor writing one gauge.
A chip that measures several things (for example, temperature and humidity)
is one sensor writing several gauges, so `mqtt.rs` still sees a flat
list.

### `fak-core/src/moisture.rs` (revised)

`Calibration` is pure, so it lives in `fak-core`, where the workspace split
already moved `percent_moisture_from_reading`. It replaces that function.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Calibration {
    dry_mv: u16,
    wet_mv: u16,
}

impl Calibration {
    /// # Errors
    ///
    /// Returns `CalibrationError::DryNotAboveWet` unless `dry_mv > wet_mv`.
    pub const fn new(dry_mv: u16, wet_mv: u16) -> Result<Self, CalibrationError>;

    /// Returns 0 to 100.
    ///
    /// # Panics
    ///
    /// Never: `new()` guarantees `dry_mv > wet_mv`, so the result always fits
    /// in a `u8`.
    #[must_use]
    pub fn percent(&self, millivolts: u16) -> u8;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationError {
    DryNotAboveWet { dry_mv: u16, wet_mv: u16 },
}

// #[derive(thiserror::Error)] on the enum generates both impls:
// - fmt::Display: "dry reading (<dry_mv> mV) must be above wet reading (<wet_mv> mV)"
// - core::error::Error
```

`new` is a `const fn`: a function the compiler can also run while it builds,
because it only compares two numbers and builds a value. The firmware uses
that to check its calibration at build time (see
[the boot sequence](#boot-sequence)):

```rust
// src/main.rs
const MOISTURE_SENSOR_01_CALIBRATION: Calibration = match Calibration::new(2309, 780) {
    Ok(calibration) => calibration,
    Err(_) => panic!("moisture-01: dry reading must be above wet reading"),
};
```

- The compiler computes a `const` item while building. A `panic!` during that
  computation is a build error, so a mistyped calibration like
  `new(780, 2309)` never reaches the board.
- It's a `match`, not `.expect(..)`, because `Result::expect` can't be called
  in a `const` context.
- `new` is still an ordinary function at run time, for values that only
  arrive at run time (the deferred `config/desired` calibration).

The doc sections answer pedantic lints that apply to public items in a
library (see the workspace split, section 7). `# Panics` is required because
`percent` narrows with `try_from(..).expect(..)`, and `expect` can panic. The
section says why it never does, which states the invariant out loud.

`CalibrationError` implements `core::error::Error`, which is the same trait
that `std` re-exports as `std::error::Error` (stable since Rust 1.81). `?` and
`anyhow` treat it exactly the same. Using the `core` path says that this pure
code needs nothing from the operating system.

`CalibrationError` is a typed error, not `anyhow`, because `fak-core` is a
library (see [Errors](#errors)). Its `Display` and `Error` impls come from
`thiserror`'s derive, with the message in an `#[error("..")]` attribute.
`thiserror` is `fak-core`'s only dependency. It only generates code, so it
doesn't break the boundary rule (no ESP-IDF, no logging).

### `src/moisture_sensor.rs` (revised)

```rust
#[derive(Debug, Clone, Copy)]
struct Sample {
    millivolts: u16,
    percent: u8,
    ts: u64,
}

/// The shared part: what everyone reads.
pub struct MoistureGauge {
    name: &'static str,
    latest: Cell<Option<Sample>>,
}

/// The hardware part: only its own `run()` loop uses it.
pub struct MoistureSensor<'d, C: AdcChannel> {
    calibration: Calibration,
    refresh_interval: embassy_time::Duration,
    adc_channel_driver: AdcChannelDriver<'d, C, &'d AdcDriver<'d, C::AdcUnit>>,
}
```

| Item | Visibility | Purpose |
|---|---|---|
| `MoistureGauge::new(name)` | public | Starts with `latest` set to `None`. |
| `MoistureGauge::store(&self, Option<Sample>)` | private | The only way to write `latest`. |
| `impl Gauge for MoistureGauge` | public | `latest()` maps the sample to `Reading { value: Value::from(percent), ts }`. |
| `MoistureSensor::new(calibration, pin, adc, refresh_interval)` | public | Each sensor unit gets its own calibration and refresh interval. |
| `MoistureSensor::run(&mut self, gauge: &MoistureGauge)` | public, `async` | Loops forever: calls `self.sample()`, stores `Some` or `None`, logs (see below), then `Timer::after(refresh_interval).await`. |
| `MoistureSensor::sample(&mut self) -> anyhow::Result<Sample>` | private | Averages 30 `read()` calls, computes the percent, stamps `ts`. Returns the first error it hits. |

`run()` logs on changes, not on every sample, so a broken sensor doesn't
flood the log ten times a second. It keeps a local `failing: bool`:

- `Err(e)` while not failing: `log::warn!` with `{e:#}`, then set `failing`.
- `Ok` while failing: `log::info!` that the sensor recovered, then clear it.
- Every `Ok`: `log::debug!` with millivolts and percent.

Two consequences, both intended:

- The `debug` line still prints ten times a second while
  `lector_humedad::moisture_sensor` is in `DEBUG_TARGETS`. That's useful during
  development. Removing the module from the list silences it.
- A *different* error while already failing isn't logged. Only the first
  error of each failure period is.

Design decisions:

- **Sensor and gauge are separate structs.** `run()` gets the only
  `&mut MoistureSensor`, so the compiler guarantees nothing else reads the
  hardware. No runtime borrow check is involved. Everyone else borrows
  `&MoistureGauge`, which needs only `Cell`.
- **Units in names.** `AdcChannelDriver::read()` returns millivolts, not raw
  ADC counts (`esp-idf-hal` `src/adc.rs:882`). Keeping `read()` keeps the
  current calibration values (2309 mV dry, 780 mV wet) valid.
- **`Calibration` can only exist if it's valid.** Its fields are private, so
  the only way to build one is `new()`. This rules out division by zero and
  subtraction underflow in `percent()`. It replaces the module-level constants,
  so each sensor unit has its own calibration.
- **Percent is a `u8`.** It converts to the trait's value with
  `Value::from(percent)`.
- **No silent `as` casts.** Widening uses `u32::from`. Narrowing uses
  `try_from(..).expect("<why it can't fail>")`.
- **One `Cell<Option<Sample>>`.** A single `set()` replaces millivolts, percent,
  and timestamp together, so they can't get out of sync. `None` means no valid
  sample.
- **`sample()` returns `Result`, the gauge stores `Option`.** `Result` says why
  a sample failed, which `run()` logs. The gauge only needs to know whether a
  valid sample exists, which is what `Option` means.
- **Timestamps come from `SystemTime::now()`.** That's safe because sensors only
  start after SNTP has synced. If the conversion to Unix seconds fails anyway,
  `sample()` returns an error.
- **`MoistureGauge` stays in the firmware.** Rust privacy is per module, so the
  private `store()` is callable by `MoistureSensor` in the same module and by
  nothing else. Moving the gauge to `fak-core` would force `store()` to be
  fully public.

Comment fixes in the existing file:

- Dry gives the highest millivolt value and wet the lowest. The current doc
  comment says the opposite.
- The attenuation comment says 12 dB, matching `attenuation::DB_12`.

Unchanged: the generics and lifetime (`'d`, `C: AdcChannel`), borrowing
`&AdcDriver` instead of owning it, the `u32` accumulator for averaging, and
`anyhow` for the firmware's own errors.

### Tests

All in `fak-core`, run with `cargo test-core`:

- `moisture`: the five existing cases move to
  `Calibration::new(2309, 780)?.percent(..)`, in tests that return
  `Result<(), CalibrationError>`. A new test checks that
  `Calibration::new(780, 2309)` returns
  `Err(CalibrationError::DryNotAboveWet { dry_mv: 780, wet_mv: 2309 })`, and
  one checks that `dry_mv == wet_mv` is rejected too.
- `topics`: the `DeviceId::from_mac` format (lowercase, no separators,
  leading zeros kept, for example `[0x0a, ..]` gives `0a...`), and both topic
  strings.
- `payload`: the exact JSON for `Value::Integer` (including a negative one),
  `Value::Bool`, `online`, and `OFFLINE`.
- `readout`: `readout_for::<FixtureFourDigits>` with `None`, 0, 9999, -999, 10000,
  -1000, 70000, -70000, `i32::MAX`, `i32::MIN`, `Bool(true)`, and
  `Bool(false)`; `readout_for::<FixtureTenToTwenty>` with 5 (`TooLow`), 10 and 20
  (`Number`), 25 (`TooHigh`), -5 (`TooLow`), and 300 (`TooHigh`)
  ([the display rule](#fak-coresrcreadoutrs-new)). Both are test-only
  screens. `FixtureFourDigits` uses `Number = i16` and `DRAWABLE_RANGE = FOUR_DIGITS`, the
  same constant the firmware uses, so the test range can't drift from the real
  one. `FixtureTenToTwenty` uses `Number = u8` and `DRAWABLE_RANGE = 10..=20`: 25 fits in a `u8`
  but is above the range, and -5 and 300 don't fit in a `u8` at all, so the
  three `TooHigh`/`TooLow` paths are each covered.
- `link`: each row of the table in [`wifi::monitor`](#wifimonitor).
- `fault`: the code and the text of each `Fault` variant (`1` and `E-01` for
  `Wifi`, `2` and `E-02` for `Sntp`, `3` and `E-03` for `Mqtt`)
  ([error codes](#fak-coresrcfaultrs-new)).

### `fak-core/src/readout.rs` (new)

The display rule is split in two: what a reading means, which is the same for
every display, and whether it fits, which depends on the display. `fak-core`
holds the meaning, the rule that applies a screen's capacity to it, and the
capacity of each kind of screen. The firmware draws the result.

```rust
use std::ops::RangeInclusive;

use crate::fault::Fault;
use crate::gauge::{Reading, Value};

/// What a screen shows: the meaning of one reading, or a fault. `N` is the
/// screen's number type.
///
/// For a reading, build it with `readout_for`, which keeps `Number` inside
/// the screen's `DRAWABLE_RANGE`. A hand-built `Number` outside that range is
/// a bug; what a screen draws for it is up to the screen (the TM1637 clamps).
/// Setup builds `NoReading` and `Fault` directly, before any reading
/// exists. `readout_for` is the only producer of `Number`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readout<N> {
    /// An integer inside the screen's `NumericScreen::DRAWABLE_RANGE`.
    Number(N),
    /// An integer above the screen's `NumericScreen::DRAWABLE_RANGE`.
    TooHigh,
    /// An integer below the screen's `NumericScreen::DRAWABLE_RANGE`.
    TooLow,
    /// `Bool(true)`.
    On,
    /// `Bool(false)`.
    Off,
    /// No reading yet, or the last read failed.
    NoReading,
    /// The board hit a fault. Never returned by `readout_for`.
    Fault(Fault),
}

/// The capacity of a kind of screen.
pub trait NumericScreen {
    /// The number type the screen's driver takes: a primitive integer type.
    type Number: TryFrom<i32> + PartialOrd + Copy;
    /// The integers this screen can draw. Must not be empty.
    const DRAWABLE_RANGE: RangeInclusive<Self::Number>;
}

/// What a 4-digit 7-segment display can draw: four characters, and a
/// negative number spends one on the minus sign.
pub const FOUR_DIGITS: RangeInclusive<i16> = -999..=9999;

#[must_use]
pub fn readout_for<S: NumericScreen>(reading: Option<Reading>) -> Readout<S::Number> {
    let Some(Reading { value, .. }) = reading else {
        return Readout::NoReading;
    };
    match value {
        Value::Bool(true) => Readout::On,
        Value::Bool(false) => Readout::Off,
        Value::Integer(v) => match S::Number::try_from(v) {
            Ok(n) if S::DRAWABLE_RANGE.contains(&n) => Readout::Number(n),
            Ok(n) if n > *S::DRAWABLE_RANGE.end() => Readout::TooHigh,
            Err(_) if v > 0 => Readout::TooHigh,
            _ => Readout::TooLow,
        },
    }
}
```

Design notes:

- `readout_for` converts and checks the range in one place, and returns the
  number already in the type the screen's driver takes. The TM1637 screen
  receives a `Readout<i16>` and passes the `i16` straight to `r_i16_4`, so
  drawing has no conversion that can fail and no reason to panic. An earlier
  draft returned `Number(i32)` and left `i16::try_from` to the screen. That
  `Err` could only mean a bug in `readout_for`, and the project rule for
  broken invariants (`expect`, section 6) would have rebooted the board over a
  number that didn't fit. The reader rejected that as out of proportion
  (2026-11-06).
- The inner `match` has four arms:
  - `Ok(n)` inside `DRAWABLE_RANGE`: the number.
  - `Ok(n)` above `DRAWABLE_RANGE.end()`: `TooHigh`. The comparison is with the
    range's end, not with zero, so it is correct for ranges that don't contain
    zero, such as `10..=20`.
  - `Err(_)` with `v > 0`: `v` doesn't fit in `S::Number` at all, and is
    above it. Comparing with zero is correct here, because every primitive
    integer type (`i8` to `i128`, `u8` to `u128`) contains 0, so a value
    outside the type is above it when positive and below it when negative.
    `NonZero` types meet the trait's bounds but don't contain 0, and are out
    of scope: with `Number = NonZeroI32`, 0 would come out as `TooLow`.
  - Everything else (`Ok` below the range, `Err` with `v <= 0`): `TooLow`.
    One `_` arm instead of two arms with the same body, which
    `clippy::match_same_arms` (pedantic) would flag.
- The guards are needed because `DRAWABLE_RANGE` can't be used as a range pattern
  for the number: it is a `RangeInclusive` value, so matching an `i16`
  against it fails with E0308 (mismatched types). Separate `MIN` and `MAX`
  consts on the trait wouldn't help either: `S::MIN..=S::MAX` as a pattern
  fails with `error[E0158]: constant pattern cannot depend on generic
  parameters` (both checked with rustc 1.100 nightly, 2026-11-06). The last arm has no guard,
  because guarded arms don't count toward exhaustiveness.
- `Number` is an associated type, bounded by what `readout_for` needs:
  `TryFrom<i32>` to convert from `Value::Integer`, `PartialOrd` to compare
  with the range's ends, and `Copy` so `Readout` stays `Copy`. A screen with
  room for any `i32` (for example a 16x2 LCD) sets `Number = i32` and
  `DRAWABLE_RANGE = i32::MIN..=i32::MAX`. `TryFrom<i32> for i32` comes from the
  standard library's blanket impl with `Error = Infallible`, so the `Err` arm
  never runs for it.
- `NumericScreen::Number` (the associated type: which number type a screen
  takes) and `Readout::Number` (the variant: a number to draw) share a name
  but are different things. In `Draw::show`, `Readout<Self::Number>` uses the
  first, and a `Readout::Number(n)` arm matches the second.
- `DRAWABLE_RANGE` has the type `RangeInclusive<Self::Number>`, so the compiler
  checks that its ends fit the driver's type: `-999..=70000` doesn't compile
  for `i16`. An empty `DRAWABLE_RANGE` (for example `20..=10`) does compile, and
  makes every integer `TooHigh` or `TooLow`. The doc comment states the
  contract.
- `NumericScreen` holds only capacity, with no drawing and no `async`. It
  describes a screen only from the side `readout_for` depends on: which
  integers it can draw. Drawing is I/O and lives in the firmware (`Draw` in `src/display.rs`). This keeps
  `fak-core` pure, and the test screens need only `type Number` and
  `const DRAWABLE_RANGE`.
- `FOUR_DIGITS` lives in `fak-core` so the tests and the firmware's TM1637
  screen share one value.
- Anyone can still write `Readout::<i16>::Number(12345)`, because the fields
  of an enum variant are always public. It wouldn't panic, but `r_i16_4` would
  clamp it to `9999`. The guarantee rests on a convention: `readout_for` is
  the only producer of `Number`, and the doc comment on `Readout` says so. The type that
  would enforce it is deferred (section 8).
- The function was called `shown_value` in an earlier version of this
  section. It returns a `Readout`, not a `Value`, and with a screen parameter
  `readout_for::<S>(reading)` reads as "the readout for this reading on `S`"
  (decided 2026-11-06).
- The module is `readout`, not `display`, so it can't be mixed up with the
  firmware's own `crate::display`, which drives the TM1637.
- `Readout::Fault` is a variant, not a separate method on the firmware's
  `Draw` trait, so a screen's `show` has one `match` that covers everything
  the screen can be asked to draw. Adding the variant makes that `match`
  stop compiling (E0004, non-exhaustive patterns) until the screen draws
  faults too. `readout_for` is unchanged: it matches on `Value`, not on
  `Readout`, and a reading never becomes a fault.

### `fak-core/src/fault.rs` (new)

```rust
use core::fmt;

/// A failure the board shows as a code on its display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// WiFi didn't connect during setup.
    Wifi,
    /// The clock didn't sync over SNTP during setup.
    Sntp,
    /// MQTT didn't connect during setup.
    Mqtt,
}

impl Fault {
    /// The number shown after `E-`. Always between 1 and 99.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Fault::Wifi => 1,
            Fault::Sntp => 2,
            Fault::Mqtt => 3,
        }
    }
}

/// Writes the code as shown and logged: `E-01`, `E-02`, `E-03`.
impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "E-{:02}", self.code())
    }
}
```

| Code | Variant | Meaning | Raised by |
|---|---|---|---|
| `E-01` | `Wifi` | WiFi didn't connect | `wifi::connect`, or reading the MAC address |
| `E-02` | `Sntp` | The clock didn't sync | `sntp::sync` |
| `E-03` | `Mqtt` | MQTT didn't connect (broker unreachable, or it refused the board) | `mqtt::start` or `mqtt::wait_connected` |

Design notes:

- The enum is the validation. Only the listed faults exist, each with one
  code, so no code can be made up at the call site and no newtype is needed
  around the number.
- `code` has no wildcard arm, so a new variant doesn't compile until it gets
  a number. Nothing checks that two variants don't share a number, or that a
  number stays below 100; the tests pin each variant's code and text, and the
  doc comment states the range.
- The text `E-01` lives here, in `Display`, and not in each screen. The log
  and the display then show the same code, and a host test checks its format.
  `{:02}` pads to two digits, so the text is exactly four characters for
  codes up to 99, which is what a 4-digit display needs.
- `Fault` implements `Display` but not `core::error::Error`. It names a
  failure for the person in front of the board. The cause stays in the
  `anyhow::Error` that travels with it (see
  [the boot sequence](#boot-sequence)).
- Only setup failures have codes for now. Faults while the tasks run, such
  as the WiFi monitor's restart, are deferred (section 8, item 6).

### `src/display.rs` (new)

```rust
pub type TM1637Display =
    TM1637<4, Async, PinDriver<'static, Output>, PinDriver<'static, Output>, embassy_time::Delay>;

/// A screen the firmware can draw a `Readout` on.
pub trait Draw: NumericScreen {
    type Error: std::fmt::Debug;

    async fn show(&mut self, readout: Readout<Self::Number>) -> Result<(), Self::Error>;
}

/// The TM1637 module as a `NumericScreen` and a `Draw`.
pub struct TM1637Screen(TM1637Display);

impl TM1637Screen {
    /// Runs the driver's `init()` and wraps the display, so a
    /// `TM1637Screen` is always initialized.
    pub async fn init(display: TM1637Display) -> Result<Self, tm1637_embedded_hal::Error<GpioError>>;
}

impl NumericScreen for TM1637Screen {
    type Number = i16;
    const DRAWABLE_RANGE: RangeInclusive<i16> = FOUR_DIGITS;
}

impl Draw for TM1637Screen {
    type Error = tm1637_embedded_hal::Error<GpioError>;

    async fn show(&mut self, readout: Readout<i16>) -> Result<(), Self::Error>;
}

pub async fn display_loop<S: Draw>(gauge: &dyn Gauge, screen: &mut S);
```

Notes:

- `Draw: NumericScreen` makes `NumericScreen` a supertrait: every `Draw` is
  also a `NumericScreen`, so `display_loop` can call `readout_for::<S>` and
  `show` on the same `S`.
- `type Error: std::fmt::Debug` puts the bound on the trait, so every caller
  can log the error without a `where` clause.
- `async fn show` is `async` because the TM1637 driver is (`Async` mode). The
  `async_fn_in_trait` lint, which warns that callers can't require a `Send`
  future, fires for any `pub` trait reachable from outside the crate, in a
  binary crate too. `main.rs` declares `mod display;` (private, like
  `mod moisture_sensor;` today), so `Draw` isn't reachable and the lint
  doesn't fire, and no attribute is needed. `display` must stay private:
  `pub mod display;` brings the warning back and fails
  `clippy -D warnings` (checked with rustc 1.100 nightly, 2026-11-06; with
  the module private, an `#[expect(async_fn_in_trait)]` is reported as
  unfulfilled).
- `Draw` is not dyn compatible: `async fn` in a trait makes `&dyn Draw` fail
  with E0038. `display_loop` takes a generic `S: Draw`. The firmware has one
  display chosen at compile time, so nothing needs `dyn` (see section 8 for
  choosing one at runtime).
- `TM1637Screen` wraps the driver in a newtype because of the orphan rule:
  the firmware can't implement a trait from `fak-core` (`NumericScreen`) on a
  type from `tm1637-embedded-hal`, but it can on its own wrapper.
- The error type is the driver's `tm1637_embedded_hal::Error<ERR>`
  (`error.rs:5` in 0.5.3, re-exported at the crate root), where `ERR` is the
  pins' error. `PinDriver` implements `embedded_hal::digital::ErrorType` with
  `type Error = GpioError` (esp-idf-hal 0.47.0, `gpio.rs:1199`). The driver's
  error implements `Debug` but not `std::error::Error`, as section 6 expects.

Every 100 ms, `display_loop` computes `readout_for::<S>(gauge.latest())` and
calls `screen.show(readout).await` only when the readout differs from the
last one drawn. It keeps that one in a local
`last_drawn: Option<Readout<S::Number>>`:

- It starts as `None`, so the first readout is always drawn.
- After a successful write it becomes `Some(readout)`.
- After a failed write it goes back to `None`, so the next tick draws again
  even if the value returned to what was on the display before.
- Comparing works because `Readout` derives `PartialEq`, and
  `S::Number: PartialOrd` already requires `PartialEq`.

A moisture percentage changes rarely, so most ticks write nothing to the
TM1637. The cost: a digit corrupted by electrical noise stays wrong until
the value changes, because nothing rewrites it. That's accepted for now; a
slow periodic redraw would be the fix. What the TM1637 draws for each
`Readout`:

| Reading | `Readout` | TM1637 shows |
|---|---|---|
| `None` | `NoReading` | `----` |
| `Integer(v)`, `v` in `-999..=9999` | `Number(v)` | the number, right-aligned |
| `Integer(v)`, `v > 9999` | `TooHigh` | `HIGH` |
| `Integer(v)`, `v < -999` | `TooLow` | `  LO` |
| `Bool(true)` | `On` | `  On` |
| `Bool(false)` | `Off` | ` OFF` |
| (none: built by setup) | `Fault(fault)` | `E-01`, `E-02`, or `E-03` |

`display_loop` never produces `Fault`, because `readout_for` doesn't return
it. Setup shows it directly, before the tasks start (see
[the boot sequence](#boot-sequence)). `show` draws it with
`options().str(&fault.to_string())`: `Fault`'s `Display` text is already the
four characters to draw, and `from_ascii_byte` maps `E`, `-`, and the digits
(`mappings.rs:602-646`).

The TM1637 bounds are -999 and 9999 because the display draws at most four
characters, and a negative number spends one on the minus sign. Without them,
`r_u16_4` and `r_i16_4` would clamp (`tm1637-embedded-hal` 0.5.3,
`numbers.rs:240` and `numbers.rs:672`), and 12345 would show as `9999`: a
wrong number that looks right. Out-of-range values get a word instead of
dashes so the display tells which side the value fell off.

The words are limited to what a 7-segment digit can draw.
`mappings::from_ascii_byte` maps `H`, `I`, `G`, `L`, `O`, `F`, lowercase `n`,
and `-`, but has no `W` and no uppercase `N` (both fall to `_ => 0`, a blank
digit). That is why the words are `LO` and `On` rather than `LOW` and `ON`
(decided 2026-11-06).

`TM1637Screen::show` draws every `Number(n)` with `r_i16_4(n)`. In 0.5.2,
`r_i16_4(0)` draws `  -0` (zero falls through to the negative branch). The
fix (JadKHaddad/tm1637#31) shipped in 0.5.3, which the firmware locks; there
`r_i16_4(0)` draws `   0` (decided 2026-11-06). Each word is written as the
full 4-character string from the table (`"----"`, `"HIGH"`, `"  LO"`,
`"  On"`, `" OFF"`), for example `options().str("  LO").display().await`.
`str` goes through `StrParser`, which calls `from_ascii_byte` (`str.rs:5`).
The padding matters: `Align<4>::align` only truncates and writes from
position 0 (`align.rs:20-37`), so a bare `"LO"` would write two digits and
leave the previous right-hand digits on the display.

A failed write to the display is logged as a warning on the first failure
only, the same way as the sensor, and as `info` when a write succeeds again.
It is retried on the next tick.

The display never touches sensor hardware.

## 5. `main.rs`, boot sequence, and configuration

### Configuration

Credentials come from a gitignored `cfg.toml`, which `build.rs` reads on
the development machine at build time:

```toml
[lector-humedad]
wifi_ssid = "..."
wifi_password = "..."
mqtt_host = "..."
mqtt_password = "..."
# Optional. Defaults to 1883.
# mqtt_port = 1883
# Optional. Defaults to 0.pool.ntp.org.
# sntp_server = "..."
```

`build.rs` checks the file and passes each value to the compiler as an
environment variable named `CFG_` plus the key in upper case. For example:
`cargo::rustc-env=CFG_WIFI_SSID=...`. The firmware reads them in
`src/config.rs`:

```rust
//! Settings from `cfg.toml`, fixed at compile time.
//! `build.rs` checks the file and passes each value as an environment variable.

pub const WIFI_SSID: &str = env!("CFG_WIFI_SSID");
pub const WIFI_PASSWORD: &str = env!("CFG_WIFI_PASSWORD");
pub const MQTT_HOST: &str = env!("CFG_MQTT_HOST");
pub const MQTT_PORT: &str = env!("CFG_MQTT_PORT");
pub const MQTT_PASSWORD: &str = env!("CFG_MQTT_PASSWORD");
pub const SNTP_SERVER: &str = env!("CFG_SNTP_SERVER");
```

Until a constant has a reader, it carries
`#[expect(dead_code, reason = "...")]`, which names the task that adds the
reader. `expect` fails the build once the warning is gone, so the attribute
can't outlive its reason.

- There's no `mqtt_user`, because the username is the device ID.
- `mqtt_port` is optional. Without it, the board uses 1883, the default in
  `build.rs` (`DEFAULT_MQTT_PORT`). `build.rs` parses it as a `u16`, which
  rejects negative numbers and values above 65535, and fails the build on 0.
  `config::MQTT_PORT` is a `&str`, because `env!` can only give text. `run()`
  parses it into a `u16` with `.context(..)`, as a safety net.
- `sntp_server` is optional. Without it, the board uses `0.pool.ntp.org`,
  the same server `EspSntp::new_default()` uses. The default lives in
  `build.rs` (`DEFAULT_SNTP_SERVER`). Set it to a hostname or an IP address
  to use a local SNTP server instead. An IP address skips DNS, because
  lwIP's DNS lookup returns IP literals directly (`dns.c:1798` in ESP-IDF
  v6.1's lwIP).
- A committed `cfg.toml.example` shows the expected keys, with placeholders
  such as `"your-ssid"`.
- `build.rs` parses the file with `serde` and `toml` into a `Config` struct
  (`String` fields, `sntp_server` as `Option<String>`, `mqtt_port` as
  `Option<u16>`), with
  `#[serde(deny_unknown_fields)]` on the file and on the `[lector-humedad]`
  table. It fails the build if `cfg.toml` is missing or can't be read
  (with the I/O error), if it isn't valid TOML, if the table or a required
  key is missing, if a key is unknown (a typo such as `wifi_sid`), if a
  value is empty or still has its placeholder, if a value contains a line
  break (a `cargo::` instruction ends at the line break), or if `mqtt_host`
  or `sntp_server` isn't a bare hostname or IP address (`is_bare_host`). A
  scheme or a port in `mqtt_host` would build a broker URL that never
  connects.
- `build.rs` prints `cargo::rerun-if-changed=cfg.toml`. Editing the file
  reruns the checks, and a changed value recompiles the firmware, because
  Cargo tracks `rustc-env` values.
- Why not `toml_cfg`, which `std-training` uses: three problems found while
  implementing Task 7, checked with `toml-cfg` 0.2.0.
  - In `build.rs`, the macro fixes its constant when the script is compiled,
    not when it runs. It marks `cfg.toml` as a compile dependency (with an
    `include_bytes!` it generates) only when the file exists. After one
    build without `cfg.toml`, creating the file reruns the old script
    without recompiling it, so the check still sees the defaults. The build
    script's dep-info file in `target/` lists `cfg.toml` only after a build
    that found it.
  - A value with `"` or `\` (common in WiFi passwords) makes the macro fail
    with "Failed to parse ... as a valid token!".
  - In `main.rs`, the macro looks for `cfg.toml` on its own path (from
    rustc's `--out-dir`) and parses it with `toml` 0.8. When it can't find
    or parse the file, every field becomes its default `""` without an
    error, even after `build.rs` accepted the file.
- Values are plain text in the firmware binary, as with any compile-time
  constant. They also appear in Cargo's saved build script output in
  `target/` and in `cargo build -vv`. Both stay on the development machine.
- A parse error quotes the offending line of `cfg.toml`, value included.
  With a typo in a password key, the password shows in the build output.
  Accepted: it only happens on a local build with a broken file, and CI's
  values are made up.
- CI has no `cfg.toml`, because the file is gitignored. The workflow writes
  one with made-up values (not the example's placeholders) before it runs
  `devenv test`. `build.rs` stays strict and has no bypass.
- `build.rs` keeps calling `embuild::espidf::sysenv::output()`.

### Which `Duration`

- `embassy_time::Duration` for async timing: `Timer`, `Ticker`,
  `with_timeout`, and every timeout or interval in this design's own
  functions (`wait_connected`, `sntp::sync`, `refresh_interval`).
- `core::time::Duration` where ESP-IDF configuration requires it, such as
  `MqttClientConfiguration::keep_alive_interval`, and in `fak-core`
  (`LinkMonitor::step`), which doesn't depend on `embassy-time`. It's written
  out in full in both places.
- `FreeRtos::delay_ms` takes a plain `u32` of milliseconds.

### Boot sequence

```rust
use anyhow::Context as _; // adds .context() to Result and Option
use std::convert::Infallible;

const MOISTURE_SENSOR_01_CALIBRATION: Calibration = match Calibration::new(2309, 780) {
    Ok(calibration) => calibration,
    Err(_) => panic!("moisture-01: dry reading must be above wet reading"),
};

/// Names for the entries of the task array in `run()`, in the same order.
const TASK_NAMES: [&str; 4] = ["moisture sensor", "display", "MQTT publish", "WiFi monitor"];

fn main() {
    esp_idf_svc::sys::link_patches();
    match run() {
        Err(e) => restart::fail_and_restart(&e),
    }
}

/// What network setup hands over once everything is connected.
struct Network {
    wifi: EspWifi<'static>,
    mqtt: MqttHandle,
    /// Never read. Kept so the SNTP client stays alive and keeps the clock in sync.
    _sntp: EspSntp<'static>,
}

/// A network setup failure: the code to show, and the cause to log.
struct SetupFailure {
    fault: Fault,
    source: anyhow::Error,
}

fn run() -> anyhow::Result<Infallible> {
    logging::init().context("setting log levels")?; // see section 6
    let peripherals = Peripherals::take().context("taking peripherals")?;
    let sysloop = EspSystemEventLoop::take().context("taking the system event loop")?;

    // 1. The display comes first, so a later failure can show its code.
    let tm1637 = /* TM1637 on GPIO5 (CLK) and GPIO6 (DIO) */;
    let mut screen = block_on(display::TM1637Screen::init(tm1637))
        .map_err(|e| anyhow::anyhow!("{e:?}"))
        .context("initializing the display")?;
    show_on_display(&mut screen, Readout::NoReading); // dashes while the network comes up

    // 2. The network, in order. A failure shows its code and restarts from here.
    let mut network = match setup_network(peripherals.modem, sysloop) {
        Ok(network) => network,
        Err(SetupFailure { fault, source }) => {
            show_on_display(&mut screen, Readout::Fault(fault));
            // Not `return Err(..)`: returning would drop `screen` and release its pins.
            restart::fail_and_restart(&source.context(format!("setup failed with code {fault}")));
        }
    };

    // 3. The sensor comes online.
    let adc1 = AdcDriver::new(peripherals.adc1).context("creating the ADC1 driver")?;
    let moisture_gauge = MoistureGauge::new("moisture-01");
    let mut sensor = MoistureSensor::new(
        MOISTURE_SENSOR_01_CALIBRATION,
        peripherals.pins.gpio0,
        &adc1,
        Duration::from_millis(100),
    )
    .context("creating the moisture sensor")?;
    let gauges: [&dyn Gauge; 1] = [&moisture_gauge];

    // 4. Run forever. The tasks never end; if one does, it's a bug, so restart.
    let tasks: [Pin<Box<dyn Future<Output = ()> + '_>>; 4] = [
        Box::pin(sensor.run(&moisture_gauge)),
        Box::pin(display::display_loop(&moisture_gauge, &mut screen)),
        Box::pin(mqtt::publish_loop(&gauges, &network.mqtt)),
        Box::pin(wifi::monitor(&mut network.wifi)),
    ];
    let ((), index) = block_on(select_array(tasks));
    Err(anyhow::anyhow!("the {} task ended, but tasks run forever", TASK_NAMES[index]))
}

/// Connects WiFi, syncs the clock, and connects MQTT, in that order. Tags a
/// failure with the `Fault` of the step that failed.
fn setup_network(modem: Modem<'static>, sysloop: EspSystemEventLoop) -> Result<Network, SetupFailure> {
    let (wifi, device_id) = connect_wifi(modem, sysloop)
        .map_err(|source| SetupFailure { fault: Fault::Wifi, source })?;
    let sntp = sntp::sync(config::SNTP_SERVER, Duration::from_secs(30))
        .context("syncing time over SNTP")
        .map_err(|source| SetupFailure { fault: Fault::Sntp, source })?;
    let mqtt = connect_mqtt(&device_id)
        .map_err(|source| SetupFailure { fault: Fault::Mqtt, source })?;
    Ok(Network { wifi, mqtt, _sntp: sntp })
}

fn connect_wifi(
    modem: Modem<'static>,
    sysloop: EspSystemEventLoop,
) -> anyhow::Result<(EspWifi<'static>, DeviceId)> {
    let wifi = wifi::connect(config::WIFI_SSID, config::WIFI_PASSWORD, modem, sysloop)
        .context("connecting to WiFi")?;
    let mac = wifi.get_mac(WifiDeviceId::Sta).context("reading the MAC address")?;
    let device_id = DeviceId::from_mac(mac);
    log::info!("device id: {device_id}");
    Ok((wifi, device_id))
}

fn connect_mqtt(device_id: &DeviceId) -> anyhow::Result<MqttHandle> {
    let port = config::MQTT_PORT
        .parse::<u16>()
        .context("parsing the MQTT port")?;
    let mqtt = mqtt::start(device_id, config::MQTT_HOST, port, config::MQTT_PASSWORD)
        .context("starting the MQTT client")?;
    mqtt::wait_connected(Duration::from_secs(30)).context("waiting for the MQTT broker")?;
    Ok(mqtt)
}

/// Draws `readout` now, outside the display task. A failed write is only
/// logged: it must not replace the error that setup is about to report.
fn show_on_display(screen: &mut display::TM1637Screen, readout: Readout<i16>) {
    if let Err(e) = block_on(screen.show(readout)) {
        log::warn!("failed to write to display: {e:?}");
    }
}
```

Here `Duration` is `embassy_time::Duration`.

Notes on the error codes:

- The display is initialized before the network, so it exists when a network
  step fails. `block_on` runs one future to completion on the current
  thread, and it works before the task array exists. Setup uses it for
  `TM1637Screen::init` and for each `show`, so setup stays ordinary
  top-to-bottom code and needs no `async`.
- `setup_network` groups the three network steps. Each step returns
  `anyhow::Result`, and `map_err` wraps a failure in a `SetupFailure` that
  carries the step's `Fault`. The closure `|source| SetupFailure { fault:
  Fault::Wifi, source }` takes the `anyhow::Error` and builds the struct;
  `source` alone is shorthand for `source: source`.
- `SetupFailure` is a plain struct that doesn't implement `std::error::Error`.
  It travels one level, from `setup_network` to the `match` in `run()`,
  which takes it apart with the pattern `Err(SetupFailure { fault, source })`.
  This follows the rule in section 6: the caller branches on which step
  failed, so the failure has a type, not just a message.
- On a failure, `run()` shows the code, adds one more context line to the
  cause, and calls `fail_and_restart` itself. The log then names the same
  code the display shows: `setup failed with code E-01`, with the chain below
  it.
- That arm calls `fail_and_restart` and doesn't `return Err(..)` for a
  reason. Returning from `run()` drops `screen`, and dropping a `PinDriver`
  resets its pin to disabled with no pull resistors (`esp-idf-hal` 0.47.0,
  `gpio.rs:1164-1166` and `1393-1399`). CLK and DIO would be left floating
  during the 10-second pause, and the code would stay readable only if the
  display module's own pull-up resistors held the lines. `fail_and_restart`
  never returns (`-> !`), so `screen` is never dropped and the pins stay
  driven until the restart. The `!` type also fits the `match`: an arm that
  never returns is accepted where a `Network` is expected.
- The TM1637 keeps showing the last thing written to it, and nothing else
  draws during the pause, so the code stays for the full 10 seconds.
- Failures outside `setup_network` have no code. Before it, they're
  `logging::init`, taking the peripherals or the event loop, and the display
  itself. After it, they're the ADC and the sensor. None of them is a network
  outage, and the log still reports them. Codes for them are deferred
  (section 8, item 6).
- `network.mqtt` and `network.wifi` are borrowed separately in the task
  array, one shared and one `&mut`. The borrow checker tracks each field of
  a struct on its own, so the two borrows don't conflict.
- `peripherals.modem`, `peripherals.adc1`, and `peripherals.pins.gpio0` each
  move out of `peripherals` at a different point. Rust allows moving fields
  out of a struct one by one (a partial move), as the current `main.rs`
  already does.

Notes:

- `main()` doesn't return a `Result`. Setup errors propagate with `?` out of
  `run()`, and `main()` hands them to `fail_and_restart`. `anyhow`'s `?`
  converts `EspError` and any other type that implements `std::error::Error`
  automatically.
- `run()` returns `anyhow::Result<Infallible>`, not `anyhow::Result<()>`.
  `Infallible` has no values, so `run()` can only return `Err`, which matches
  what it does: its tasks run forever. The `match` in `main()` needs no `Ok`
  arm, because Rust (1.82 and later) treats `Ok(Infallible)` as impossible.
  `Result<!>` would say the same, but `!` as a type parameter is still
  unstable.
- The calibration isn't a setup step: `MOISTURE_SENSOR_01_CALIBRATION` was already
  checked when the firmware was built.
- Each step adds a `.context(..)`. Without it, a failure logs only the inner
  error, such as `ESP_ERR_TIMEOUT`, with no hint of which step failed. With
  it, the log names the step first and the cause after it.
- `select_array` (`embassy_futures::select`) runs all four tasks and finishes
  as soon as *any* of them finishes, returning that task's output and its
  index in the array. The tasks are endless loops, so one finishing means a
  bug. `run()` turns that into an error naming the task, and `main()` restarts
  the board. With `join_array`, which waits for *all* tasks, a single stopped
  task would go unnoticed (a frozen display while everything else runs), and
  if all of them stopped, `main()` would return and leave the MQTT thread
  running on its own.
- The `((), index)` pattern matches the output: `()` because every task
  returns `()`, then the index. `TASK_NAMES[index]` stays in bounds only
  while both arrays have the same length. `select_array` returns an index
  below the task array's length, and the compiler checks each array against
  its own type annotation, but nothing ties the two annotations together.
  The names must also be in the same order as the tasks. Keep the two arrays
  in step when adding a task.
- `select_array` takes an array, and array elements must share one type. Each
  `async fn` returns its own anonymous future type, so the explicit
  `Pin<Box<dyn Future<Output = ()> + '_>>` annotation coerces all four to the
  same boxed trait object type.
- The borrows coexist: `&mut sensor`, `&mut screen`, and `&mut network.wifi`
  are each borrowed once, and `moisture_gauge` is only borrowed shared (by `sensor.run`,
  `display_loop`, and `gauges`).
- The `Online` message at boot comes from the callback's first `Connected`, so
  setup doesn't publish anything itself.
- `Network::_sntp` keeps the SNTP client alive for as long as `network`
  lives. The leading underscore tells the compiler the field is unread on
  purpose, so it doesn't warn.
- Sensors start only after SNTP has synced, so every `ts` is a real time. The
  display starts earlier, but until the tasks run it only shows dashes or an
  error code, neither of which has a timestamp.
- `sntp::sync(server: &str, timeout: Duration) -> anyhow::Result<EspSntp<'static>>`
  (in `src/sntp.rs`, new) creates `EspSntp::new(&conf)`, where `conf` is
  `SntpConf { servers: [server], ..Default::default() }`, and polls
  `get_sync_status()` with `FreeRtos::delay_ms` until it returns
  `SyncStatus::Completed`, or returns an error after the timeout. It's
  blocking, which is fine because it runs before the executor starts.
- `SntpConf::servers` is an array sized by `CONFIG_LWIP_SNTP_MAX_SERVERS`
  (`esp-idf-svc` `src/sntp.rs:81,145`), which defaults to 1
  (`lwip/Kconfig`). So `[server]` has exactly the right length, and one
  configured server replaces the default instead of adding a fallback. If
  that setting is ever raised, this array literal stops compiling, which
  flags the spot to update.
- `EspSntp` copies the server name into a `CString` it keeps
  (`src/sntp.rs:270-274,286`), so `server` only needs to live for the call.

### Boot loops, documented

Setup failures restart the board after a 10-second pause. During the pause,
the display shows the code of the step that failed:

- WiFi doesn't connect (wrong SSID or password, access point off): `E-01`
  after the 5 attempts.
- No internet, or an unreachable `sntp_server`: SNTP times out after 30 s,
  the display shows `E-02`, and the board reboots about every 40 seconds.
- Broker down or wrong credentials: `wait_connected` times out after 30 s,
  the display shows `E-03`, same cycle. A restart doesn't fix wrong
  credentials, but the code points to MQTT, and the esp-mqtt C library
  logs the reason ("bad username or password") on every cycle.

While setup runs, the display shows `----`. So a board stuck in a boot loop
alternates between dashes and its code.

### `src/restart.rs` (new)

```rust
pub fn fail_and_restart(reason: &anyhow::Error) -> ! {
    log::error!("restarting: {reason:?}");
    // buzzer sound goes here
    FreeRtos::delay_ms(10_000);
    esp_idf_svc::hal::reset::restart()
}
```

- The return type `!` means the function never returns. `reset::restart` is
  also `-> !`, so this type-checks.
- `reset::restart` is the HAL's safe wrapper around `esp_restart`
  (`esp-idf-hal` `src/reset.rs:189`), so this function needs no `unsafe`
  block.
- It's blocking on purpose. When the WiFi monitor calls it from inside a
  future, blocking the executor doesn't matter, because the board is about to
  restart.
- The 10-second delay keeps a persistent failure from turning into a tight
  reboot loop.

### Build configuration

- `Cargo.toml`:
  - Add `serde` 1 (feature `derive`) and `toml` 1.2.1 as build
    dependencies.
  - Add `embassy-futures` (`select_array`). Version 0.1.2 is already in
    `Cargo.lock` as a transitive dependency.
  - Add `embassy-sync` (`Signal`). Version 0.8.0 is already in `Cargo.lock` as
    a transitive dependency.
  - `esp-idf-svc`, `esp-idf-hal`, and `esp-idf-sys` come from crates.io,
    with no `[patch.crates-io]`. Their git repositories were archived when
    upstream moved to the `esp-rs/esp-idf` monorepo, and a published registry
    version can't change, so `Cargo.lock` alone keeps them from drifting.
  - Add the MQTT C library as a remote component:

    ```toml
    [[package.metadata.esp-idf-sys.extra_components]]
    remote_component = { name = "espressif/mqtt", version = "1.1.0" }
    ```

    ESP-IDF v6 no longer ships esp-mqtt. `esp-idf-sys` downloads it from
    the component registry, and `esp-idf-svc` compiles its `mqtt` module only
    when the component is present (`esp_idf_comp_espressif__mqtt_enabled`,
    `src/lib.rs:90`). Without this block, `esp_idf_svc::mqtt` doesn't exist,
    and the build fails with `unresolved import esp_idf_svc::mqtt`, an error
    that doesn't mention the missing component.
  - The component version is pinned so it can't drift: a range like
    `"1.*"` moves to each new 1.x release. `esp-idf-sys` writes
    the string unchanged into `idf_component.yml`
    (`build/native/cargo_driver/config.rs:185`), and the component manager
    reads a bare `"1.1.0"` as exactly 1.1.0 (checked with its
    `idf_component_tools.semver.SimpleSpec`).
- `sdkconfig.defaults`: add `CONFIG_MQTT_PROTOCOL_5=y`. Without it,
  `MqttProtocolVersion::V5` and the MQTT5 C functions don't exist. The option
  is defined in the component's `Kconfig` (default `n` in 1.1.0).
- `.gitignore`: `cfg.toml` is already ignored. (`Cargo.lock` is committed by
  the workspace split.) The component manager's lock file,
  `components_esp32c3.lock`, is ignored too, so the exact version in
  `Cargo.toml` is the only thing that pins `espressif/mqtt`.

## 6. Errors and logging

### Errors

**Libraries return typed errors, the application uses `anyhow`.**

- `fak-core` is a library. Its functions return their own error types, such
  as `CalibrationError`: an `enum` that implements `core::error::Error`. A
  caller or a test can `match` on it, and `Debug` shows the values involved.
- The firmware is the application. Its functions return `anyhow::Result`, and
  every setup step adds `.context(..)` ([boot sequence](#boot-sequence)).
- Rule of thumb for new code: if a caller would ever branch on *which* error
  happened, write an `enum`. If it only logs or restarts, use `anyhow`.
- Error types that don't implement `std::error::Error`, such as the TM1637
  driver's error and `embassy_time::TimeoutError`, are converted to
  `anyhow::Error` with `.map_err(..)` at the call site. The message depends
  on what the error carries: `anyhow!("{e:?}")` when its `Debug` text says
  something (the TM1637 error), and a fixed message when it doesn't
  (`TimeoutError`, in `wait_connected`).

**`Result` or `Option`.** `Result` when the caller should know why something
failed (`MoistureSensor::sample`). `Option` when "nothing there" is a normal
state (`Gauge::latest`).

**Log or propagate, not both.** A function either returns the error with `?`
or handles it (logs it and continues). Doing both logs the same failure twice.

**Formatting an `anyhow::Error`:**

| Format | Output | Use |
|---|---|---|
| `{e}` | Outermost message only | Rarely: it hides the cause. |
| `{e:#}` | The whole chain on one line: `outer: inner` | Warnings inside loops. |
| `{e:?}` | The whole chain over several lines, with `Caused by:` | `fail_and_restart`. |

**Panics are for bugs only.** The target uses `panic = abort`, so a panic
prints ESP-IDF's panic output and reboots right away, skipping
`fail_and_restart`'s 10-second pause. So:

- `expect("<why it can't fail>")` and `unreachable!` only where a failure
  would mean a broken invariant, never for I/O, network, or input.
- No bare `unwrap()` outside tests.

**What happens when something fails:**

| Where | Failure | What happens | Log |
|---|---|---|---|
| Setup (`run()`, before the tasks start) | Any | `?` up to `main()`, then `fail_and_restart` | `error`, from `fail_and_restart` |
| Setup, inside `setup_network` | WiFi, SNTP, or MQTT | The display shows `E-01`, `E-02`, or `E-03`, then `run()` calls `fail_and_restart` | `error`, with the code in the chain |
| Setup, `show_on_display` | Write to TM1637 | Setup carries on | `warn` |
| Build time | Invalid `MOISTURE_SENSOR_01_CALIBRATION` | The firmware doesn't compile | Compiler error |
| `run()`, after the tasks start | A task ends (a bug) | `select_array` returns, then `fail_and_restart` | `error`, naming the task |
| `MoistureSensor::run` | ADC read or clock | Gauge set to `None`, retried next interval | `warn` on the first failure, `info` on recovery |
| `display_loop` | Write to TM1637 | Retried on the next tick | `warn` on the first failure, `info` on recovery |
| `MqttHandle::send_reading` | Channel full | Reading dropped | `warn` |
| MQTT thread | Property setter fails | That publish skipped | `error` |
| MQTT thread | Publish returns `Err` | Message stays in the outbox | `warn` |
| Event callback | `Disconnected`, `Error` | The C client reconnects on its own | `warn`, `error` |
| `wifi::monitor` | WiFi down | A reconnect attempt on every check, restart after 3 min | `warn` on the drop and if its first reconnect call fails, `debug` if a retry call fails, `info` on recovery |
| Anywhere | Broken invariant | Panic, immediate reboot | ESP-IDF panic output |

### Logging

The firmware logs through the `log` crate's macros, with
`esp_idf_svc::log::init_from_esp_idf()` as the backend, as today. `fak-core`
doesn't log ([workspace split](2026-10-17-workspace-split-design.md),
section 4).

How filtering works (`esp-idf-svc` `src/log.rs`, ESP-IDF v6.1
`components/log`):

- `init_from_esp_idf` sets the `log` crate's maximum level to
  `CONFIG_LOG_MAXIMUM_LEVEL` (Debug, from `sdkconfig.defaults`).
- Each message is then checked against ESP-IDF's level for its *tag*. For
  Rust, the tag is the log target, which defaults to the module path, such as
  `lector_humedad::moisture_sensor`.
- Tags match exactly (`strcmp`), not by prefix. Setting `lector_humedad`
  doesn't cover `lector_humedad::moisture_sensor`, which is why `main.rs` sets
  both today.
- A tag with no level set uses `CONFIG_LOG_DEFAULT_LEVEL`, which is Info.
- `set_target_level` calls `esp_log_level_set`, so it also sets C tags, such
  as `wifi` or `mqtt_client`.

#### `src/logging.rs` (new)

```rust
/// Rust modules logged at Debug. ESP-IDF matches tags exactly, so every new
/// module is added here. A module left out logs at Info, never more.
const DEBUG_TARGETS: &[&str] = &[
    "lector_humedad",
    "lector_humedad::display",
    "lector_humedad::logging",
    "lector_humedad::moisture_sensor",
    "lector_humedad::mqtt",
    "lector_humedad::restart",
    "lector_humedad::sntp",
    "lector_humedad::wifi",
];

/// Installs the logger and sets each target's level.
pub fn init() -> anyhow::Result<()>;
```

`init` replaces the two `set_target_level` calls in `main.rs` today.

#### Levels

| Level | Meaning | Examples |
|---|---|---|
| `error` | Needs attention, or a restart is coming | `fail_and_restart`, property setter failure |
| `warn` | Degraded, but recovers on its own | Sensor or display failing, MQTT disconnected, dropped reading |
| `info` | Lifecycle, once per event | Device ID, WiFi up, SNTP synced, MQTT connected, recoveries |
| `debug` | Per-sample values | Millivolts and percent of each sample |
| `trace` | Unused for now | |

#### Rules

- **Log changes, not repetitions.** A failure that repeats every iteration is
  logged when it starts and when it ends.
- **Log where the context is.** The caller of a pure function logs, not the
  function.
- **Never log secrets.** `wifi_password` and `mqtt_password` never appear in a
  log line, not even at `debug`. The SSID, broker host, and device ID are
  fine.
- **Inline format arguments:** `"{percent}"`, not `"{}", percent` (`clippy`'s
  `uninlined_format_args`).

## 7. Open verification items

Check each item against the locked versions, not against documentation for
other versions. If a result contradicts this design, bring it back for a
decision before adapting the code.

| # | Item | Why it matters |
|---|---|---|
| 1 | The binding for `esp_mqtt5_client_set_publish_property` is generated after `CONFIG_MQTT_PROTOCOL_5=y` | Expected: `esp-idf-sys` (0.38.1, `bindings.h:426-429`) includes `mqtt5_client.h` under that option when either `ESP_IDF_COMP_MQTT_ENABLED` (ESP-IDF v5) or `ESP_IDF_COMP_ESPRESSIF__MQTT_ENABLED` (the v6 remote component) is set, and the binding structs derive `Default`. The same build is the first time `esp-idf-svc`'s `mqtt` module compiles against the esp-mqtt 1.1.0 bindings: the v6.1 builds so far had no MQTT component. `esp-idf-svc`'s CI builds it with ESP-IDF v6.0 and `"1.*"`, not v6.1. ESP-IDF v6 also turns C warnings into errors by default, including in managed components. |
| 2 | The MQTT thread's stack high-water mark | Starts at 6144 bytes. Measure on the board and adjust. |
| 3 | How long the MQTT thread can wait on the client's API lock | DNS (about 7 s per configured DNS server) plus up to two `network_timeout` periods (default 10 s each), so about 30 s with one DNS server. At one reading a minute, a channel of 8 is enough. Confirm on the board. |
| 4 | `ONLINE_REQUESTED.signal(())` from esp-mqtt's task wakes the MQTT thread | Confirmed in source: the waker notifies the MQTT thread's FreeRTOS task directly (`esp-idf-hal` 0.48.0 `task.rs:950-954`), which works from any task. Confirm on the board that `online` arrives. |

Measured on the board while doing Tasks 12 and 13 (2026-11-30):

- Item 1: the binding is generated and the firmware compiles and connects
  with `CONFIG_MQTT_PROTOCOL_5=y`.
- Item 2: not measured yet. The stack is still 6144 bytes.
- Item 3: with the broker down for 347 s (connection refused, not a DNS
  failure), `client.publish` returned at once every time. The readings were
  logged exactly 10.000 s apart for the whole outage, so neither the MQTT
  thread nor the executor stalled. The DNS and `network_timeout` worst case
  was not exercised.
- Item 4: `online` arrives on every connect, including the reconnect after the
  outage.
- No restart during the outage. After the broker came back, `online` was
  published first and the readings resumed.
- `published reading` in the log means "queued in the esp-mqtt outbox", not
  "delivered". While disconnected, `publish` queues the message and returns
  `Ok`, so `READINGS_CHANNEL` never filled.
- The outbox keeps a message for `MQTT_OUTBOX_EXPIRED_TIMEOUT_MS` (30 s). After
  the 347 s outage only 8 readings reached the broker, the oldest from 28 s
  before the reconnect. Keeping readings through a long outage needs a store
  of its own, such as internal flash. That is not designed yet, and the
  drop-on-full `TODO`s in `mqtt.rs` mark the place.
- After the reconnect the broker delivered duplicates and out of order
  readings (`ts` 206 three times, 226 before 216). QoS 1 allows duplicates.
  The cause was not verified. It is harmless on a retained topic, where the
  newest message wins, but a consumer that keeps history must drop duplicates
  by `ts`.

Verified during reviews:

- `AdcChannelDriver::read()` takes `&mut self` and returns millivolts.
- `EspWifi::new(modem, sysloop, Some(nvs))`, `BlockingWifi::wrap`, and
  `esp_wifi_set_max_tx_power` match, with `Modem<'static>` as the modem type.
- `EspWifi::connect` is non-blocking: it forwards to `WifiDriver::connect`,
  which only calls `esp_wifi_connect()` (`esp-idf-svc` `src/wifi.rs:671-678`,
  `1733`). ESP-IDF documents that call as starting one connection attempt.
- `EspWifi::get_mac(&self, WifiDeviceId) -> Result<[u8; 6]>`, and `is_up()`
  returns `Result<bool>`.
- `CONFIG_MQTT_PROTOCOL_5=y` is the option that enables MQTT5.
- `EspMqttClient::new_cb` requires `F: FnMut(EspMqttEvent) + Send + 'static`;
  `EspMqttClient` implements `RawHandle` and `Send`.
- `esp_mqtt5_client_set_publish_property` stores a pointer, and early publish
  returns leave it in place (`mqtt5_client.c:503-531`,
  `mqtt_client.c:2500-2633`).
- The API lock is a recursive mutex. esp-mqtt's task holds it while
  connecting and while running the event callback. The callback can also run
  on the MQTT thread, during a publish whose socket write fails, with the lock
  held there too.
- `CONFIG_MQTT_SKIP_PUBLISH_IF_DISCONNECTED` defaults to `n`, so publishing
  while disconnected queues the message instead of failing.
- `esp_mqtt_client_destroy` doesn't read the publish property pointer.
- The target uses `panic-strategy: abort`, so a panic reboots the board instead
  of unwinding.
- `embassy-sync` 0.8.0: `Signal::new` is `const`, and its
  `CriticalSectionRawMutex` is a recursive FreeRTOS mutex on ESP-IDF, safe
  across tasks.
- `embassy-time` 0.5.1: `with_timeout` and `Ticker` exist. `TimeoutError`
  doesn't implement `std::error::Error`.
- `esp-idf-hal`'s `block_on` wakes through a task notification, which another
  task can trigger.
- A host mock of the task array compiles under the borrow checker.
- Mosquitto expires retained messages with an MQTT5 message expiry (confirmed
  by the project owner).

Verified while writing section 6:

- `init_from_esp_idf` sets `log`'s maximum level to `CONFIG_LOG_MAXIMUM_LEVEL`
  and checks each message with `esp_log_level_get(target)`; `set_target_level`
  calls `esp_log_level_set` (`esp-idf-svc` `src/log.rs:187-256`).
- ESP-IDF compares tags with `strcmp`, and `"*"` sets every tag
  (`components/log/src/log_level/tag_log_level/`). `CONFIG_LOG_DEFAULT_LEVEL`
  defaults to Info (`components/log/Kconfig.level`).
- `Peripherals::take` and `EspSystemEventLoop::take` return
  `Result<_, EspError>`, and `anyhow::Context` is implemented for `Option` too.

Re-verified after moving to ESP-IDF v6.1 (2026-10-20). The firmware, which
has no MQTT code yet, builds against v6.1 with the locked crates and without
the MQTT component. The C-side claims above were re-checked in the ESP-IDF
v6.1 tree and esp-mqtt `v1.1.0`. The registry's 1.1.0 package matches the
`v1.1.0` git tag for every cited file.

- esp-mqtt: the property setter, `make_publish`, the early returns, the
  recursive API lock, the abort on a failed write, the inline event dispatch,
  the 6144-byte task stack, and `destroy` behave as described. The `Kconfig`
  defaults are unchanged: `MQTT_PROTOCOL_5=n`,
  `MQTT_SKIP_PUBLISH_IF_DISCONNECTED=n`, and
  `MQTT_OUTBOX_EXPIRED_TIMEOUT_MS=30000`. The only changed path is the
  inflight limit (see [The MQTT thread](#the-mqtt-thread)).
- ESP-IDF: `esp_wifi_set_max_tx_power(int8_t)` still exists, `phy_init`
  still logs "NVS has not been initialized", `LWIP_SNTP_MAX_SERVERS` still
  defaults to 1, the pthread default priority is still 5, and log tags still
  match with `strcmp`. DNS through `getaddrinfo` has no timeout the caller
  can set, and lwIP gives up after about 7 seconds per DNS server.
- The `esp-idf-svc` and `esp-idf-hal` citations are unchanged, because their
  commits didn't move.

## 8. Deferred

These are separate pieces of future work.

1. **Runtime calibration through `config/desired` and `config/reported`.**
   Pieces this needs, none designed yet:
   - **Subscribing.** Only the MQTT thread can call the client, so
     subscribing becomes another source the MQTT thread waits on, next to
     `ONLINE_REQUESTED` and `READINGS` (a `select3`, or a `Signal` if it's a
     state such as "resubscribe now").
   - **Resubscribing.** With `cleanStart: false`, subscriptions survive a
     resumed session, but not a new one. The callback must request a
     resubscribe when `Connected` reports `session_present == false`.
   - **Receiving.** Messages arrive in the callback on esp-mqtt's task. The
     callback must copy the payload into an owned value and pass it on through
     a channel, because event data is only valid until the callback returns
     and `Cell` isn't safe across threads.
   - **Applying.** The handler builds the value with `Calibration::new()`, so
     invalid input is rejected where it arrives. Each sensor needs its own
     calibration message channel (not an ADC channel), or an addressed message,
     and `MoistureSensor::run()` must wait on both its timer and that message
     channel (`select`).
2. **Multi-gauge sensors.** Follow the sensor and gauge split from
   section 4 when the first such chip is added.
3. **Full WiFi reconnection handling.** The WiFi monitor retries every
   5 seconds and restarts after 3 minutes. A fuller version would retry
   with backoff and keep the board running through long outages.
   Two cases it doesn't handle, found in review: a station that is
   associated but never gets an IP address (a broken DHCP server) is
   skipped on every check until the restart, because nothing calls
   `disconnect()`. And a connection attempt that takes longer than 5 seconds
   gets a new `connect()` call on the next check. The board test showed
   neither (association took about 2.4 s).
4. **Choosing the screen at runtime.** `Draw` isn't dyn compatible (section
   4), so the display is picked at compile time. Picking it from
   configuration would need an enum over the screens, or a second trait with
   no associated items and no `async fn`. Because `Readout<N>` differs per
   screen, that trait can't take a `Readout`. It would take the reading, for
   example `fn show_reading(&mut self, r: Option<Reading>) -> Pin<Box<dyn
   Future<Output = anyhow::Result<()>> + '_>>`, with a blanket impl for every
   `S: Draw` that calls `readout_for::<S>`.
5. **A type that enforces `readout_for`'s range.** Today anyone can write
   `Readout::<i16>::Number(12345)`. A newtype with a private field,
   `pub struct Drawable<S: NumericScreen>(S::Number)`, built only through
   `Drawable::new(n) -> Option<Self>`, which checks `S::DRAWABLE_RANGE`, would make
   that fail to compile outside the `readout` module (E0603, checked
   2026-11-06). The cost: `Readout<N>` becomes `Readout<S>` holding
   `Number(Drawable<S>)`, so the screen type appears in every signature. And
   `#[derive(Debug, Clone, Copy, PartialEq, Eq)]` on `Readout<S>` and
   `Drawable<S>` doesn't work: `derive` requires `S` itself to be `Debug`,
   `Clone`, `Copy` and so on, and `TM1637Screen` owns `PinDriver`s, which are
   none of those (esp-idf-hal 0.47.0, `gpio.rs:422`, and `Drop` at
   `gpio.rs:1164`). The impls would be written by hand, bounded on
   `S::Number`, which then needs `Debug + Eq` in `NumericScreen::Number`'s
   bound. Another option is to key `Drawable` on a zero-sized capacity marker
   type that implements `NumericScreen`, instead of on the screen that owns
   the pins. Worth it once something besides `readout_for`
   builds a `Readout::Number`, such as a boot self-test showing `8888`.
   (`Readout::Fault` is built by hand already, but it carries a `Fault`, not
   a number, so it has no range to enforce.)
6. **More status indication.** Setup failures show a code on the display
   (section 4, `fault.rs`). Still open:
   - Codes for faults while the tasks run: the WiFi monitor's restart, a
     task that ended, a failing sensor. The display is borrowed by
     `display_loop` then, so the fault has to reach that loop, for example
     through a shared `Cell<Option<Fault>>` that the loop checks before the
     gauge. Whether a fault replaces the reading or alternates with it is
     undecided.
   - Codes for setup failures outside the network (the ADC, the sensor).
   - **Why the last boot ended.** The board runs without USB, so a panic,
     a crash in C code (WiFi, MQTT), a watchdog or a brownout must be
     visible without the serial log. None of these pass through
     `fail_and_restart`, and C crashes, watchdogs and brownouts don't pass
     through a Rust panic hook either. At boot, read
     `esp_idf_svc::hal::reset::ResetReason::get()` (esp-idf-hal 0.47.0,
     `reset.rs:7`; variants include `Panic`, `TaskWatchdog`,
     `InterruptWatchdog`, `Brownout`), show a code on the display for the
     abnormal ones, and publish the reason over MQTT once connected. New
     `Fault` variants and codes still to choose. Also set
     `CONFIG_ESP_SYSTEM_PANIC_REBOOT_DELAY_SECONDS=10` in
     `sdkconfig.defaults` (today it's 0), so a panic at every boot doesn't
     become a fast reboot loop.
   - A buzzer sound in `fail_and_restart` (active or passive buzzer still to
     decide; free and safe pins are GPIO1, GPIO3, GPIO4, GPIO7, and GPIO10).
   - LEDs.
7. **Remaining `fak/v1` topics.** `meta/identity`, `meta/capabilities` (unit,
   minimum, maximum, and interval per reading; a `Value::kind()` method would
   help), `meta/metrics`, and `actionables/*`.
8. **Migrate to per-message properties upstream.** When
   [espressif/esp-mqtt#343](https://github.com/espressif/esp-mqtt/pull/343),
   [esp-rs/embedded-svc#87](https://github.com/esp-rs/embedded-svc/pull/87),
   and [esp-rs/esp-idf-svc#678](https://github.com/esp-rs/esp-idf-svc/pull/678)
   land, and the esp-mqtt part ships in an `espressif/mqtt` release, replace
   the pointer-based property setter in the MQTT thread. `mqtt.rs`, the
   `espressif/mqtt` version, and the `esp-idf-svc` version (plus
   `embedded-svc`, if its version moves) change; ESP-IDF itself doesn't. As
   of 1.1.0, the esp-mqtt part hasn't shipped.
9. **Fractional values.** If a sensor needs them, add a fixed-point variant
   such as `Decimal { mantissa: i32, scale: u8 }` instead of floats. The
   ESP32-C3 has no floating-point unit.
10. **Integers beyond `i32`.** Change `Integer(i32)` to `Integer(i64)`.
11. **Fixes in `fak-docs` and `fak-supporting`.**
   - Readings use `"value"`, but the actionable `state` example uses `"v"`.
     Pick one.
   - Document the boolean payload (`{ "value": true, "ts": <ts> }`).
   - Document that `ts` is the measurement time, not the send time.
   - `acl.md` lists `meta/health`, but `organizacion-topicos.md` names it
     `meta/metrics`. Pick one.
   - The readings example uses the reading ID `moisture`; this firmware uses
     `moisture-01`. Align the example.
   - `fak-supporting/config/mosquitto.conf` has no `acl_file`, so the ACL in
     `acl.md` isn't enforced yet.
12. **A limit for MQTT outages after boot.** At boot, `wait_connected`
    restarts the board if the broker doesn't accept it within 30 seconds.
    After boot nothing watches the MQTT connection: if the broker goes away
    or the credentials are revoked, esp-mqtt retries forever and the board
    keeps running without publishing. A later version could apply the
    `LinkMonitor` idea to MQTT (restart, or show a status, after a set time
    disconnected).

Already supported, no extra design needed: several moisture sensors on one
board. Each gets its own gauge, sensor, and calibration. Adding one means
another `MoistureGauge::new(...)` and `MoistureSensor::new(...)` on a
free ADC pin (GPIO1 to GPIO4), plus adding the gauge to `gauges` and the sensor to the task
list.

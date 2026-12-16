# fak-esp review fixes and second-device features

Branch `feat/fak-esp`, PR #1. Comes from the Opus review of 2026-12-16.
Part A fixes defects. Part B adds features that make a second device easy to build.
Every task ends with the gate (`devenv test --no-tui`) green and one commit.
Never run plain `cargo test` at the workspace root: it builds for the ESP target.

## Part A: fixes

### Task A1: comments and manifests in English

- [x] Translate every Spanish comment and doc line in `fak-core/`, `fak-esp/` and the three `Cargo.toml` files to English.
  Known places: `fak-esp/src/wifi.rs` (around lines 130, 135, 140, 153, 160, 210), `fak-core/src/topics.rs:7-8,53-54`, `fak-core/src/payload.rs:25`, `Cargo.toml:54,60,113`, `fak-esp/Cargo.toml:2`, `fak-core/Cargo.toml:2`.
  Find the rest with `grep -rnP '[áéíóúñ¿¡]|\b(que|el|la|los|es|hay|para)\b' fak-core fak-esp Cargo.toml`.
  Keep the meaning, drop profanity ("una verga", "huevada").
- [x] `fak-esp/Cargo.toml:13`: drop "from Task 8 of the fak-esp plan on"; the sentence must stand without the plan.
- [x] `fak-esp/src/mqtt.rs:209`: "see the plan's open items" becomes "see section 11 of `docs/superpowers/specs/2026-12-11-fak-esp-design.md`".
- [x] `fak-core/Cargo.toml`: add `repository.workspace = true` and `publish.workspace = true`, as in `fak-esp/Cargo.toml:6-7`.

### Task A2: error messages and docs consistency

- [x] Rule: an `#[error(...)]` that names a failed step uses a gerund, like `"creating the WiFi driver"`, and never starts with "can't".
  Leaf variants that describe a condition (`ConnectTimeout` at `mqtt.rs:46`, timeouts in `sntp.rs` and `wifi.rs`) stay as they are.
  - `fak-esp/src/sntp.rs:17` -> `"starting the SNTP client"`.
  - `fak-esp/src/sntp.rs:26` -> `"reading the system clock after the SNTP sync"`.
  - `fak-esp/src/logging.rs:28` -> ``"setting the debug level of log target `{log_target}`"``.
  Grep `#\[error("can` in `fak-esp` for any other.
- [x] Every `fault()` doc line reads "The code this failure shows on the display.", except the display's own errors (`tm1637.rs`), which keep "The code of this failure." because they can't be shown. `moisture.rs:34` changes.
- [x] `fak-esp/src/moisture.rs:173`: `log::info!("Moisture sensor recovered")` becomes `log::warn!`, to pair with the `warn` of the failure. `fak-esp/src/display.rs` "Display recovered" (around line 146) gets the same change. `fak_esp::moisture` stays out of `MODULES` (spec section 7: its per-sample debug line would flood the log).
- [x] `fak-esp/src/display/tm1637.rs:20`: `pub type Tm1637Display` becomes private (`type`).
- [x] `fak-core/src/fault.rs` `TaskFault` docs: generic wording ("a sensor task", "the display task", "the publish task") instead of naming the moisture sensor. Spec section 8 gets one sentence: a device task with no shared variant uses a `DeviceFault`.
- [x] `mod test` -> `mod tests` in `fak-core/src/fault.rs:306` and `fak-core/src/readout.rs:89`.

### Task A3: one fault code table

- [x] `fak-core/src/fault.rs` is the only table. Spec section 8 keeps its text but its table gets a note on top: "Historical. The current table is `fak-core/src/fault.rs`. The `Today` column points to files before the fak-esp split." Do not delete the table.
- [x] `CLAUDE.md` "Error codes" bullet and `fak-esp/src/lib.rs:19` point only to `fak-core/src/fault.rs`.
- [x] `CLAUDE.md:18` ("listed in `fak_esp::logging::MODULES`"): say every module except `fak_esp::moisture`, which the binary opts into through `DEBUG_TARGETS`.
- [x] Test in `fault.rs`: per area enum, a test-only `fn variant_count(v) -> usize` is not possible from a value, so instead write a test-only exhaustive `match` (no `_` arm) that maps each variant to `()` and a hand-written `const COUNT` beside it; assert `ALL.len() == COUNT` and that every entry of `ALL` is distinct. A new variant then breaks the `match` build, which points at `COUNT` and `ALL`. Keep it as short as possible.
- [x] `table_matches_spec` (`fault.rs:340`): check every code, not 5. Rename it `table_codes` since the spec table is historical.

## Part B: features for a second device

Each new public item gets rustdoc. Each new fallible step gets a fault code in its area's free range in `fault.rs`, with the uniqueness test passing.

### Task B1: generic gauge in fak-core

Design: a gauge stores a `Reading` (`Value` plus timestamp), which is already the type every consumer reads.
What a sensor measures before converting (millivolts for moisture) stays inside the sensor: it is logged there and never stored in the gauge.
A temperature or any other quantity is a new `Value` variant, not a new gauge type. No new variant is added now.

- [x] `fak-core/src/gauge.rs`: `pub struct LatestGauge { name: &'static str, latest: Cell<Option<Reading>> }` with `pub const fn new(name) -> Self`, `pub fn store(&self, reading: Option<Reading>)`, and `impl Gauge`. Doc: not `Sync`; tasks share it inside one `block_on`.
- [x] Host tests: new gauge returns `None`; after `store(Some(r))` returns `Some(r)`; after `store(None)` returns `None`; `name()` returns the name.
- [x] `fak-esp/src/moisture.rs`: delete `MoistureGauge`. `run(&mut self, gauge: &LatestGauge)`. `sample()` returns `Sample { millivolts, percent, reading: Reading }` or keeps `percent` some other way: the debug log keeps printing both millivolts and percent. `run` stores `Some(sample.reading)` or `None`.
- [x] `src/main.rs`: `LatestGauge::new("moisture-01")`.
- [x] Update the crate example in `fak-esp/src/lib.rs` and any doc mentioning `MoistureGauge`.

### Task B2: `Network` exposes the device ID and lives forever

- [x] `network::Network` gets `pub device_id: DeviceId` (doc: derived from the station MAC, used in every topic).
- [x] `network::setup` returns `Result<&'static mut Network, SetupError>`, leaking the value with `Box::leak` like `mqtt::start` does (`mqtt.rs:202`). Doc: call once per boot; the value can't be dropped, so WiFi, SNTP and MQTT stay up.
- [x] `src/main.rs`: drop the "NEVER DROP `network`" comment; `let network = network::setup(...)`. Remove "Never drop it" from the `Network` doc.

### Task B3: failure helpers in fak-esp

Decisions from the plan review:
the library still never takes a peripheral singleton (`fak-esp/src/lib.rs:32-33`), so the `Peripherals`, event loop and NVS `take()` calls stay in each device's `main`.
The binary keeps `anyhow` (spec section 1, line 58), so `TaskExit` stays in `main.rs`.
The helpers take `&dyn Debug`, like `fail_and_restart`, because `anyhow::Error`'s `Debug` prints the whole cause chain.

- [x] `fak-esp/src/restart.rs`:
  - `pub fn fail_early(fault: Fault, reason: &dyn Debug) -> !`: logs `failed with code {fault}: {reason:?}`, then `fail_and_restart`.
  - `pub fn fail(screen: &mut impl Draw, fault: Fault, reason: &dyn Debug) -> !`: `display::show_blocking(screen, Readout::Fault(fault))`, then the same as `fail_early`.
  - Two functions, not one with `Option<&mut S>`: a bare `None` needs a type annotation, and a device without `tm1637` has no `Draw` type to name.
  - The library still never calls them; only binaries do. Say so in the module doc.
- [x] New module `fak-esp/src/adc.rs` (not feature-gated): `pub fn adc1(adc: ADC1<'static>) -> Result<AdcDriver<'static, ADCU1>, AdcError>` with `AdcError::Driver(EspError)` (message `"creating the ADC1 driver"`) mapping to `HardwareFault::Adc1`. `ADCU1` is the unit type in esp-idf-hal 0.48.0 (`adc.rs:45`). Move the ADC1 comment from `main.rs:152-155` here.
- [x] `src/main.rs`: delete its own `fail_early` and `fail`; call `restart::fail_early(fault, &reason)` and `restart::fail(&mut screen, fault, &reason)`. Each call site keeps its `anyhow` context text. Use `adc::adc1`.
- [x] Each failure keeps its code and its context text (compare every `?` and `unwrap_or_else` before and after; CLAUDE.md working style). Today's log line is `failed with code E-NN` as the outermost context of the anyhow chain; the new line must still contain `failed with code E-NN` and the full chain.
- [x] Update spec section 7 "What `main.rs` keeps" so it matches the new `main.rs`.

### Task B4: configurable publish interval and WiFi transmit power

- [ ] `mqtt::publish_loop(gauges, mqtt, interval: embassy_time::Duration)`. `main.rs` passes 60 s as a named const.
- [ ] `wifi::connect` takes the max transmit power as a parameter. `network::Config` gets `pub wifi_max_tx_power: Option<i8>`, in units of 0.25 dBm as `esp_wifi_set_max_tx_power` takes them; `None` leaves the driver default and skips the call. The Super Mini workaround (30, so 7.5 dBm) moves to `main.rs` with its comment. Verify the unit and the valid range in the ESP-IDF docs (Espressif MCP) before writing the doc line.
- [ ] The `TxPower` error message (`wifi.rs:68`) and the `WifiFault` doc (`fault.rs:100`) say "setting the WiFi max transmit power" instead of "lowering".

### Task B5: MQTT commands (subscribe and receive)

Topic: `fak/v1/devices/{device_id}/commands/{name}`.

- [ ] `fak-core/src/topics.rs`: `pub fn command_topic(device_id, name) -> String` and `pub fn command_name<'t>(device_id, topic: &'t str) -> Option<&'t str>` (the `{name}` segment when the topic is this device's command topic, else `None`). Host tests: round trip, other device, readings topic, empty name, extra segment.
- [ ] `fak-esp/src/mqtt.rs`:
  - `pub struct Command { pub name: &'static str, pub payload: Vec<u8> }`. `name` is the matching entry of the device's command list, so no `String` is allocated.
  - `mqtt::start(device_id, broker, commands: &'static [&'static str])`. `network::Config` gets `pub commands: &'static [&'static str]` so it can go to the callback and the thread.
  - `Shared` gets `commands: Channel<CriticalSectionRawMutex, Command, 4>`.
  - The `new_cb` closure needs `FnMut + Send + 'static` (esp-idf-svc `mqtt/client.rs:464`): it moves in a clone of `DeviceId` and the command list, besides `shared`.
  - `on_event`: `EventPayload::Received { topic: Some(topic), data, details: Details::Complete, .. }` -> if `command_name` returns a name that is in the list, `try_send` a `Command`; when full, `log::warn!` and drop. Chunked messages (`InitialChunk`, `SubsequentChunk`, where `topic` is `None`) are logged at `warn` and dropped: commands are small.
  - On every Connected, the MQTT thread subscribes to each command topic with `QoS::AtLeastOnce` before publishing online. The session is persistent, but resubscribing covers a broker restart without persistence.
  - Retained commands must never run again on reconnect: before each subscribe, set the MQTT 5 subscribe property `retain_handle = 2` ("do not send retained messages at subscribe") through `esp_mqtt5_client_set_subscribe_property`, with a leaked `'static` `esp_mqtt5_subscribe_property_config_t`, same pattern and SAFETY comment as the publish properties (`mqtt.rs:236-243`). Field names are in the locked header `out/managed_components/espressif__mqtt/include/mqtt5_client.h:130-133,248`.
  - A failed subscribe logs `warn` and re-signals `online_requested` after 1 s, the same way `retry_online` does, so all topics are subscribed again. It gets no fault code: it never stops the device.
  - Doc on `Command` and in the spec: publishers send commands without retain and with a message expiry, because the persistent session (`session_expiry_interval: 300`, `mqtt.rs:133`) delivers QoS 1 commands queued while the device was offline up to 5 minutes late.
  - `MqttHandle::receive_command(&self) -> impl Future<Output = Command>` reads the channel.
  - Docs that say publish-only change: `mqtt.rs:1`, `lib.rs:9`.
- [ ] `src/main.rs`: `commands: &[]` (lector-humedad has no commands yet).
- [ ] Spec: add a short section "Commands" to `docs/superpowers/specs/2026-12-11-fak-esp-design.md` with the topic and the API, and remove "subscribe" from section 11 open points if listed there.
- [ ] Board check (Claude runs it if the board is on USB): flash, boot to `published online`; with a temporary `commands: &["ping"]` and a temporary log in a task, `mosquitto_pub` to the command topic shows the log line. Revert the temporary code. If the board is not connected, note it in the PR body as untested.

## Final

- [ ] `CLAUDE.md` Layout: mention `adc`, `restart::fail`, `LatestGauge`, commands.
- [ ] Crate docs in `fak-esp/src/lib.rs` list the new modules, and the crate example (`lib.rs:39-86`) matches the new API: `LatestGauge`, `restart::fail`, `network` as `&'static mut`, `commands` in `Config`, `publish_loop` interval, `wifi_max_tx_power`. The gate runs no doctests, so check the example by hand with `cargo test --doc -p fak-esp --features tm1637,moisture` if it builds for the target, otherwise by comparing it with `main.rs`.
- [ ] Clippy pedantic clean, gate green, `/code-review` of the branch diff.
- [ ] PR #1 body: a "New features" section listing B1 to B5 as new behavior, separate from the refactor and the fixes.

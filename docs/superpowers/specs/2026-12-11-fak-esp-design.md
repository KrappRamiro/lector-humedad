# `fak-esp` design

Status: draft, 2026-12-11. Implementation plan:
`docs/superpowers/plans/2026-12-11-fak-esp.md`.

Implemented on 2026-12-15, on branch `feat/fak-esp`. The text below is kept
as it was written. These things differ in the code:

- `missing_docs` is a workspace lint (`[workspace.lints.rust]` in the root
  `Cargo.toml`), not `#![warn(missing_docs)]` in `fak-esp/src/lib.rs`
  (section 9). It also covers `fak-core` and the binary.
- `fak-esp/Cargo.toml` has no `description`, and its features use `#`
  comments after `[dependencies]` (section 4).
- `logging::install` can panic if a logger is already installed: the
  `esp-idf-svc` logger unwraps `set_logger` (section 7 says it can't fail).
- `LoggingError::SetLevel` has the field `log_target`, and the messages of
  `LoggingError` and `SntpError` start with "can't ..." or say "the
  deadline of {ms} ms" (section 7).
- `MqttHandle::wait_connected` raises the `connected` signal again after it
  succeeds, so every later call returns at once (section 7).
- `SampleError` prints its cause in the message ("reading the ADC: {0}"),
  because `run` logs only that error and never walks its source chain
  (section 7).
- `main.rs` adds the step to the boot errors that are a bare `EspError`
  (`.context("taking the peripherals")` and three more), so the log names
  the step, not only the code (section 7 passes `e.into()`).
- `MoistureGauge` and `Tm1637Screen` have no `Debug` (section 9, C-DEBUG).
- `Brightness` is re-exported at `fak_esp::display::tm1637::Brightness`, not
  at the crate root (section 7).
- The `MQTT_PORT` panic message reads "CFG_MQTT_PORT must be a u16: build.rs
  writes it from cfg.toml `mqtt_port`" (section 7).
- Board tests not run: the access point off for more than 3 minutes
  (`E-21`, plan Task 5 Steps 4-5 and Task 13 Step 7) and the physical
  display checks (plan Task 11 Step 8).

This document describes a third workspace crate, `fak-esp`: a library that
holds every piece of firmware code that another fak device could reuse. After
the change, the `lector-humedad` binary keeps only what makes it this device:
its pins, its calibration, its `cfg.toml` values, its task list, and the
decision to restart.

Source references (`file:line`) point to the locked crate versions in
`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`: `esp-idf-sys`
0.39.0, `esp-idf-svc` 0.54.2, `esp-idf-hal` 0.48.0, `embuild` 0.33.7,
`embassy-sync` 0.8.0, `embassy-time` 0.5.1, `tm1637-embedded-hal` 0.5.3.

## 1. Goal and decisions already taken

- `src/` of `lector-humedad` ends up as bare as possible. Everything another
  device could reuse moves into `fak-esp`. Each device has its own `main.rs`
  and its own `cfg.toml`.
- The library never decides to restart the device. `main.rs` decides. Today
  `src/wifi.rs:132` calls `crate::restart::fail_and_restart` from inside
  `wifi::monitor`; that call moves to `main.rs`.
- The crate is named `fak-esp` (imported as `fak_esp`). `fak-core` stays
  host-testable and free of ESP-IDF dependencies.
- Library errors are typed `enum`s derived with `thiserror`, so callers can
  tell failures apart. The binary keeps `anyhow`.
- The user types the code in small lessons. Every task leaves the gate,
  `devenv test --no-tui`, green.
- Every specific failure that can stop the device gets its own error code,
  from `E-00` to `E-99`, with a range per area. The old `E-01` to `E-03`
  are renumbered (section 8).
- Future devices live in this repository and this workspace, one binary
  crate each. `lector-humedad` stays the root package for now (section 11).

## 2. Today's layout

| File | Lines | Reusable by another device? |
|---|---|---|
| `src/main.rs` | 227 | Partly: `connect_wifi`, `connect_mqtt`, `setup_network`, `Network`, `SetupFailure`, `show_on_display` are generic. Pins, calibration, and the task array are device-specific. |
| `src/wifi.rs` | 145 | Yes. Calls `crate::restart` (line 132). Takes the NVS partition itself (line 39). |
| `src/sntp.rs` | 51 | Yes. Returns `anyhow::Result`. |
| `src/mqtt.rs` | 222 | Yes. Three module-level `static`s (lines 27, 32, 44). |
| `src/logging.rs` | 26 | Yes, except `DEBUG_TARGETS`, which names this crate's modules. |
| `src/restart.rs` | 9 | Yes. Takes `&anyhow::Error`. |
| `src/display.rs` | 91 | `Draw` and `display_loop` are generic. `TM1637Screen` is one display part. |
| `src/moisture_sensor.rs` | 150 | One sensor part. Another plant device would reuse it. |
| `src/config.rs` | 9 | No: reads this device's `CFG_*` variables. |
| `build.rs` | 152 | The checks would suit any device with WiFi and MQTT. Sharing them is deferred (section 6). |

## 3. Approaches

### A. One `fak-esp` crate, hardware parts behind Cargo features (chosen)

One library crate, `fak-esp/`, with these modules:

| Module | Feature | Contents |
|---|---|---|
| `restart` | none | `fail_and_restart`, `fail_early`, `fail` |
| `adc` | none | `adc1`, `AdcError` |
| `logging` | none | `install`, `set_debug_targets`, `MODULES` |
| `wifi` | none | `connect`, `monitor`, `Credentials`, `WifiError` |
| `sntp` | none | `sync`, `SntpError` |
| `mqtt` | none | `start`, `MqttHandle`, `publish_loop`, `Broker`, `MqttError` |
| `network` | none | `setup`, `Network`, `Config`, `SetupError` |
| `display` | none | `Draw`, `display_loop`, `show_blocking` |
| `display::tm1637` | `tm1637` | `Tm1637Screen`, `DisplayError` |
| `moisture` | `moisture` | `MoistureSensor`, `MoistureError` (the gauge is `fak_core::gauge::LatestGauge`) |

- Pro: one manifest, one place to look. A device without a TM1637 doesn't
  compile `tm1637-embedded-hal`.
- Pro: `MoistureGauge::store` stays private to the module that owns
  `MoistureSensor`, so the guarantee "only the sensor writes the gauge"
  survives the move (workspace spec, section 4, "Move decisions, not
  stateful structs").
  Superseded by the review fixes: `MoistureGauge` became the generic `fak_core::gauge::LatestGauge`, whose `store` is public so any sensor can use it.
- Con: features add a build combination (no features) that
  `--all-features` never compiles. Section 10 adds one gate line for it.

### B. `fak-esp` for platform services only; parts stay in the device

`fak-esp` gets `wifi`, `sntp`, `mqtt`, `network`, `logging`, `restart`, and
the generic `display` items. `TM1637Screen` and the moisture sensor stay in
`lector-humedad/src/` until a second device needs them.

- Pro: no features, smaller first change, follows "move it when a second
  user exists".
- Con: contradicts the stated goal ("`src/` as bare as possible"). The next
  device that needs the display repeats this move.

### C. One crate per concern

`fak-esp-net`, `fak-esp-tm1637`, `fak-esp-moisture`, each a workspace
member.

- Pro: the dependency graph states exactly what each device uses.
- Con: three manifests, three crate docs, and three sets of lints for about
  900 lines of code. `fak-esp-tm1637` would depend on `fak-esp-net` only to
  reach `display_loop`. Cargo features give the same "don't compile what you
  don't use" for less.

**Pick: A.** It meets the goal with one new manifest. Features are the
Cargo mechanism for optional parts (section 9), and the extra build
combination costs one gate line.

## 4. Crate layout and manifests

```
lector-humedad/
├── Cargo.toml            root package (the firmware) plus [workspace]
├── build.rs              unchanged
├── src/
│   ├── main.rs           pins, calibration, tasks, restart decision
│   └── config.rs         CFG_* constants (MQTT_PORT becomes a u16)
├── fak-core/             unchanged
└── fak-esp/
    ├── Cargo.toml
    └── src/
        ├── lib.rs        crate docs, feature list, module declarations
        ├── restart.rs
        ├── logging.rs
        ├── wifi.rs
        ├── sntp.rs
        ├── mqtt.rs
        ├── network.rs
        ├── display.rs
        ├── display/tm1637.rs
        └── moisture.rs
```

### Why the root stays the firmware package

esp-idf-sys reads its configuration from the root package of the workspace
(`build/config.rs:115-133`): it runs `cargo metadata` in the workspace
directory and takes `metadata.root_package()`, or the package named by
`ESP_IDF_SYS_ROOT_CRATE`. `sdkconfig.defaults` is read from the workspace
directory too. The root package is `lector-humedad` today, and nothing in
this change needs it to move. (The workspace split spec gives the same
reason.)

### `fak-esp/Cargo.toml`

```toml
[package]
name = "fak-esp"
version = "0.1.0"
edition.workspace = true
rust-version.workspace = true
description = "Reusable ESP-IDF firmware pieces for fak devices: WiFi, SNTP, MQTT, logging, displays, sensors"
repository.workspace = true
publish.workspace = true

[[package.metadata.esp-idf-sys.extra_components]]
remote_component = { name = "espressif/mqtt", version = "1.1.0" }

[features]
## Draws on a TM1637 4-digit display.
tm1637 = ["dep:tm1637-embedded-hal"]
## Reads a capacitive soil moisture sensor through ADC1.
moisture = []

[dependencies]
embassy-futures.workspace = true
embassy-sync.workspace = true
embassy-time.workspace = true
esp-idf-svc.workspace = true
fak-core = { path = "../fak-core" }
log.workspace = true
thiserror.workspace = true
tm1637-embedded-hal = { workspace = true, optional = true }

[lints]
workspace = true
```

### Root `Cargo.toml` changes

- `[workspace] members` gains `"fak-esp"`.
- A `[workspace.dependencies]` table holds the versions shared by more than
  one crate: `embassy-futures`, `embassy-sync`, `embassy-time` (no
  features), `esp-idf-svc` (no extra features), `log`, `thiserror`,
  `tm1637-embedded-hal`. Members write `<dep>.workspace = true`, and may add
  features: "features declared in this table are additive with the
  features from `[dependencies]`"
  ([Cargo Book, workspaces](https://doc.rust-lang.org/cargo/reference/workspaces.html#the-dependencies-table)).
- The firmware keeps the application-level features on its own lines:
  `embassy-time = { workspace = true, features = ["generic-queue-8"] }` and
  `esp-idf-svc = { workspace = true, features = ["critical-section", "embassy-time-driver"] }`
  (section 9, the `embassy-time` row).
- `fak-esp = { path = "fak-esp", features = ["tm1637", "moisture"] }`.
- The `[[package.metadata.esp-idf-sys.extra_components]]` block **moves** to
  `fak-esp/Cargo.toml` (section 5).
- `[lints.rust] let_underscore_drop` moves to `[workspace.lints.rust]`, and
  all three crates use `[lints] workspace = true`. The workspace table also
  sets `clippy::undocumented_unsafe_blocks = "warn"` (section 9).
- The firmware keeps its direct dependency on `esp-idf-svc` (section 6).

## 5. The `espressif/mqtt` component: where its metadata lives

esp-idf-sys collects `extra_components` from two places
(`build/native/cargo_driver/config.rs:280-375`):

1. The root package's `package.metadata.esp-idf-sys`, unless
   `ESP_IDF_SYS_EXTRA_COMPONENTS_FILE` already set the list (lines 326-336).
2. Every **direct dependency** of the root package, always (lines 338-371:
   it walks `metadata.resolve`, finds the root node, and reads each entry of
   `root_node.dependencies`).

The field's own doc comment says the same: "Can be specified in the root
crate's `package.metadata.esp-idf-sys` ... and all direct dependencies'
`package.metadata.esp-idf-sys`" (lines 52-54).

`fak-esp` is a direct dependency of `lector-humedad`, so its metadata is
read. The block moves into `fak-esp/Cargo.toml`, next to the code that needs
the component. Two consequences:

- **Move it, don't copy it.** `generate_idf_component_yml`
  (`config.rs:182-214`) writes one `name:` entry per remote component and
  doesn't remove duplicates. With the block in both manifests,
  `idf_component.yml` would hold the key `espressif/mqtt` twice.
- **Only direct dependencies count.** A future device that reaches
  `fak-esp` through another crate (device → `fak-foo` → `fak-esp`) loses the
  component, and the build fails with `unresolved import
  esp_idf_svc::mqtt` (`esp-idf-svc` compiles `mqtt` only under
  `esp_idf_comp_espressif__mqtt_enabled`, `src/lib.rs:91-97`). The crate
  docs of `fak-esp` state this rule.
- Package metadata isn't feature-aware, so the component is downloaded
  whether or not a device publishes over MQTT. Every fak device does, so
  `mqtt` is not behind a feature.

No `esp-idf-sys` build script output tracks `Cargo.toml`, so a change to
this metadata alone reuses the cached ESP-IDF build and a wrong move passes
`cargo build`. To check one, `touch sdkconfig.defaults` (which the build
script does track), build debug and release, and read
`*/out/main/idf_component.yml`, not the copies under `managed_components`.

The component manager file `components_esp32c3.lock` stays ignored, so the
exact version in `fak-esp/Cargo.toml` stays the only pin.

## 6. Build scripts, `cfg` flags, and link arguments

### How the `esp_idf_*` flags reach a crate

`esp-idf-sys` (`links = "esp_idf"`) emits the Kconfig flags as
`cargo:rustc-cfg` for itself and publishes them, with the linker arguments,
as `links` metadata (`build/build.rs:267-297`). `esp-idf-hal` and
`esp-idf-svc` relay that metadata to their own dependents
(`esp-idf-svc` `build.rs:2`, `embuild` `src/espidf.rs:935-951`). A crate gets
the flags only if its own build script calls
`embuild::espidf::sysenv::output()`, which reads `DEP_ESP_IDF_SVC_*`,
`DEP_ESP_IDF_HAL_*`, or `DEP_ESP_IDF_*` (`src/espidf.rs:895, 953-960`).

Cargo passes `links` metadata "only to immediate dependents, not transitive
dependents"
([Cargo Book, build scripts](https://doc.rust-lang.org/cargo/reference/build-scripts.html#the-links-manifest-key)).

### What follows for each crate

- **The firmware binary keeps its `build.rs` call to
  `embuild::espidf::sysenv::output()`, and keeps `esp-idf-svc` as a direct
  dependency.** The call emits the linker arguments as
  `cargo:rustc-link-arg` (`embuild` `src/build.rs:301-305`), and Cargo
  applies that instruction "only when building supported targets
  (benchmarks, binaries, `cdylib` crates, examples, and tests)" (same Cargo
  page). A library can't link on the binary's behalf. If the binary reached
  `esp-idf-svc` only through `fak-esp`, `DEP_ESP_IDF_SVC_*` would not be set
  in its build script, and linking would fail.
- **`fak-esp` gets no `build.rs` for now.** None of the moved code uses
  `#[cfg(esp_idf_...)]`. If a later module needs a Kconfig flag, `fak-esp`
  adds a `build.rs` with `embuild::espidf::sysenv::output()` and `embuild`
  as a build dependency, the same two lines `esp-idf-svc` uses.
- `--cfg espidf_time64` and `--cfg espidf_picolibc` come from `rustflags` in
  `.cargo/config.toml`, which apply to every crate of the target build.
  Nothing to do.
- `cfg.toml` values reach the code through `cargo::rustc-env`, which applies
  to the package whose build script emits it. `fak-esp` can't `env!()` them.
  It takes them as function arguments from `main.rs` (section 7).

### Sharing the `cfg.toml` checks: deferred

The checks in `build.rs` stay where they are. Sharing them between devices
is deferred until a second device exists (section 11). Two facts for that
day:

- `fak-esp` can't hold them: build dependencies compile for the host, and
  `esp-idf-sys` doesn't. `fak-core` can, because it already is a build
  dependency (`build.rs` uses `fak_core::host::is_bare_host`). The checks
  would become functions that return a `Result`, tested by
  `cargo test-core`, and each `build.rs` would panic on an `Err`, so a bad
  `cfg.toml` still fails the build.
- The `serde` struct stays per device. A shared struct merged into each
  device table with `#[serde(flatten)]` would lose `deny_unknown_fields`:
  "this attribute is not supported in combination with `flatten`, neither
  on the outer struct nor on the flattened field"
  ([serde, container attributes](https://serde.rs/container-attrs.html#deny_unknown_fields)).

## 7. Public API

Durations: `embassy_time::Duration` for timeouts, as today. Every public
item has a doc comment (`missing_docs`, section 9). `missing_docs` also
fires on each variant of a public enum and on each named field of a
variant or a public struct, so `SntpError::Timeout` needs a `///` on the
variant and another on `ms`. The sketches below leave most of those doc
comments out to stay short; the code has them. Every function that returns
`Result` has an `# Errors` section. A function that returns `Result` gets
no `#[must_use]`: `Result` is already `#[must_use]`, and clippy reports the
pair (`double_must_use`).

### `fak_esp::restart`

```rust
/// Logs `reason`, waits 10 s, and restarts the chip. Called by the binary, never by `fak-esp`.
pub fn fail_and_restart(reason: &dyn core::fmt::Debug) -> !;
/// Before the display is up: logs `failed with code {fault}: {reason:?}`, then `fail_and_restart`.
pub fn fail_early(fault: Fault, reason: &dyn core::fmt::Debug) -> !;
/// Once the display is up: shows the code on `screen`, then the same as `fail_early`.
pub fn fail(screen: &mut impl Draw, fault: Fault, reason: &dyn core::fmt::Debug) -> !;
```

`fail` and `fail_early` are two functions, not one with an `Option` screen: a bare `None` would need a type annotation, and a device without a display has no `Draw` type to name.

It takes `&dyn Debug` instead of `&anyhow::Error`, so `anyhow` stays out of
the library's API. `anyhow::Error`'s `Debug` prints the whole cause chain,
so the log line doesn't change. The decision to call it stays in `main.rs`.

### `fak_esp::logging`

```rust
/// The log targets of fak-esp's modules, for `set_debug_targets`.
pub const MODULES: &[&str] = &["fak_esp::wifi", "fak_esp::sntp", "fak_esp::mqtt", "fak_esp::network", "fak_esp::display", "fak_esp::restart"];

/// Installs the ESP-IDF logger. Can't fail. Call it first, so every later failure is logged.
pub fn install();

#[derive(Debug, thiserror::Error)]
pub enum LoggingError {
    #[error("setting the log level of `{target}`")]
    SetLevel { target: String, #[source] source: EspError },
}

impl LoggingError {
    /// The code for this failure: `E-01`.
    #[must_use]
    pub fn fault(&self) -> Fault;
}

pub fn set_debug_targets<'a>(targets: impl IntoIterator<Item = &'a str>) -> Result<(), LoggingError>;
```

Today's `logging::init` does two things: it installs the logger
(`esp_idf_svc::log::init_from_esp_idf`, which can't fail,
`esp-idf-svc` `src/log.rs:459`) and sets the per-target levels, which can
(`set_target_level` returns `EspError`, `src/log.rs:201-205`). The split
lets `main.rs` install the logger before anything else and set the levels
after the display is up, so a level failure shows `E-01` (section 8).

The binary decides which targets print `debug`:
`set_debug_targets(fak_esp::logging::MODULES.iter().chain(DEBUG_TARGETS).copied())`.
ESP-IDF matches tags exactly (`src/logging.rs:4`), and the library's
targets now start with `fak_esp::`, so `MODULES` saves each device from
listing them. `moisture` is not in `MODULES`: its per-sample `debug` line is
off today (`src/logging.rs:9`), and a device turns it on by adding
`"fak_esp::moisture"` to its own list.

### `fak_esp::sntp`

```rust
#[derive(Debug, thiserror::Error)]
pub enum SntpError {
    #[error("starting the SNTP client")]
    Start(#[source] EspError),
    #[error("the clock didn't sync within {ms} ms")]
    Timeout { ms: u64 },
    #[error("reading the system clock")]
    Clock(#[source] std::time::SystemTimeError),
}

impl SntpError {
    /// `Start` is `E-30`, `Timeout` is `E-31`, `Clock` is `E-32`.
    #[must_use]
    pub fn fault(&self) -> Fault;
}

pub fn sync(server: &str, timeout: Duration) -> Result<EspSntp<'static>, SntpError>;
```

The "clock synced: N s since 1970" log line and its `SystemTime` read move
from `main.rs:115-125` into `sync`, so the `Clock` variant replaces the
mapping `main.rs` does today. `EspSntp::new` allows one client
per program (`src/sntp.rs:182-185`, `TAKEN`); a second call returns
`Start`.

### `fak_esp::wifi`

```rust
/// What `connect` needs to join a network.
#[derive(Clone, Copy)]
pub struct Credentials<'a> { pub ssid: &'a str, pub password: &'a str }

#[derive(Debug, thiserror::Error)]
pub enum WifiError {
    #[error("creating the WiFi driver")]
    CreateDriver(#[source] EspError),
    #[error("wrapping the WiFi driver")]
    WrapDriver(#[source] EspError),
    #[error("SSID is longer than 32 bytes")]
    SsidTooLong,
    #[error("WiFi password is longer than 64 bytes")]
    PasswordTooLong,
    #[error("setting the WiFi configuration")]
    SetConfiguration(#[source] EspError),
    #[error("starting the WiFi driver")]
    StartDriver(#[source] EspError),
    #[error("lowering the WiFi transmit power")]
    TxPower(#[source] EspError),
    #[error("no association with the network after {attempts} attempts")]
    Associate { attempts: u8, #[source] source: EspError },
    #[error("no IP address after {attempts} attempts")]
    IpAddress { attempts: u8, #[source] source: EspError },
    #[error("reading the station IP address")]
    IpInfo(#[source] EspError),
    #[error("WiFi was down for {secs} s")]
    LinkDown { secs: u64 },
}

impl WifiError {
    /// One code per variant, `E-10` to `E-19` and `E-21` (section 8).
    #[must_use]
    pub fn fault(&self) -> Fault;
}

pub fn connect(
    credentials: Credentials<'_>,
    modem: Modem<'static>,
    sysloop: EspSystemEventLoop,
    nvs: Option<EspDefaultNvsPartition>,
    // In units of 0.25 dBm, valid range 8 to 84. `None` skips `esp_wifi_set_max_tx_power`.
    max_tx_power: Option<i8>,
) -> Result<EspWifi<'static>, WifiError>;

/// Watches the link forever. Returns only when it stayed down for `DOWN_LIMIT`.
pub async fn monitor(wifi: &mut EspWifi<'static>) -> Result<Infallible, WifiError>;
```

- One variant per failure, so each gets its own code (section 8). The
  messages are today's `.context(..)` texts.
- `Associate` and `IpAddress` split what `src/wifi.rs:71-75` joins with
  `and_then`: the last attempt failed either at `wifi.connect()` (wrong
  password, no access point) or at `wait_netif_up()` (associated, but no
  DHCP answer). The retry loop keeps the failed step with the error, so
  the variant names the half that failed on the last attempt.
- `Credentials` doesn't derive `Debug`: a derived `Debug` would print the
  password (MQTT spec, section 6: never log `wifi_password`).
- `connect` takes the NVS partition as a parameter, the same way
  `EspWifi::new` does (`esp-idf-svc` `src/wifi.rs:1885-1888`). Today it
  calls `EspDefaultNvsPartition::take()` itself (`src/wifi.rs:39`), which
  hides a singleton inside a library function: a device that also needs NVS
  (the offline-buffer idea) could no longer take it. The caller owns the
  singletons and hands them in (section 9).
- `monitor` returns `Err(WifiError::LinkDown { .. })` where it calls
  `restart::fail_and_restart` today. `Result<Infallible, E>` says "runs
  forever or fails": the `Ok` side has no value, so the binary unpacks it
  with an irrefutable `let Err(e) = wifi::monitor(..).await;` (patterns on
  empty types are stable since Rust 1.82; this project uses 1.99).

### `fak_esp::mqtt`

```rust
/// Where the broker is and how to log in. The user name is the device ID.
#[derive(Clone, Copy)]
pub struct Broker<'a> { pub host: &'a str, pub port: u16, pub password: &'a str }

#[derive(Debug, thiserror::Error)]
pub enum MqttError {
    #[error("creating the MQTT client")]
    Client(#[source] EspError),
    #[error("spawning the MQTT thread")]
    Thread(#[source] std::io::Error),
    #[error("the broker didn't accept the connection within {secs} s")]
    ConnectTimeout { secs: u64 },
}

pub struct MqttHandle { shared: &'static Shared }

impl MqttHandle {
    pub fn wait_connected(&self, timeout: Duration) -> Result<(), MqttError>;
    pub fn send_reading(&self, name: &'static str, payload: String);
    pub fn receive_command(&self) -> impl Future<Output = Command>;
}

impl MqttError {
    /// `Client` is `E-40`, `Thread` is `E-41`, `ConnectTimeout` is `E-42`.
    #[must_use]
    pub fn fault(&self) -> Fault;
}

pub fn start(device_id: &DeviceId, broker: Broker<'_>, commands: &'static [&'static str]) -> Result<MqttHandle, MqttError>;
pub async fn publish_loop(gauges: &[&dyn Gauge], mqtt: &MqttHandle, interval: embassy_time::Duration);
```

#### The `static` signals in a library

Today `src/mqtt.rs` holds `CONNECTED`, `ONLINE_REQUESTED`, and
`READINGS_CHANNEL` as module-level `static`s (lines 27, 32, 44). A `static`
in a library exists once per program, however many callers use it. That
was harmless in a binary with one caller. In a library it allows these
mistakes:

1. `wait_connected` is a free function. Called before `start`, it waits on
   a signal nobody will raise and fails after the timeout with a message
   that blames the broker.
2. A second `start` creates a second client and a second thread that share
   the first one's channel. The two threads take readings from the same
   queue, and both raise the same `CONNECTED`.
3. `MqttHandle::send_reading` takes `&self` only as proof that `start` ran
   (`#[allow(clippy::unused_self)]`, line 97). The handle carries no state.

The design moves the three into one struct, allocated once per `start` and
leaked to get a `&'static`:

```rust
struct Shared {
    connected: Signal<CriticalSectionRawMutex, ()>,
    online_requested: Signal<CriticalSectionRawMutex, ()>,
    readings: Channel<CriticalSectionRawMutex, QueuedReading, 8>,
}
```

- `start` does `let shared: &'static Shared = Box::leak(Box::new(Shared::new()));`.
  The event callback becomes `move |event| on_event(shared, event)`, the
  MQTT thread receives `shared`, and `MqttHandle` stores it.
- `EspMqttClient::new_cb` requires `F: FnMut(EspMqttEvent) + Send + 'static`
  (`src/mqtt/client.rs:458-465`). A closure that captures a `&'static
  Shared` is `'static`, and it is `Send` because `Shared` is `Sync`:
  `Signal` and `Channel` are built on `blocking_mutex::Mutex`, which is
  `Sync` when its raw mutex is (`embassy-sync` `src/blocking_mutex/mod.rs:34`).
  The current statics already compile, which needs the same `Sync`.
- `wait_connected` becomes a method: it can't be called without the handle
  that `start` returned. Mistake 1 can't compile.
- Each `start` gets its own `Shared`. Mistake 2 becomes two independent
  clients.
- `send_reading` reads `self.shared`, so `unused_self` and its `allow` go
  away.
- The leak is one small struct per `start`, and `start` runs once per boot.
  The thread runs forever, so nothing would ever free it anyway. This is
  the same reasoning as the leaked publish properties
  (`src/mqtt.rs:157-163`).

Rejected: keeping the statics and adding a `static STARTED: AtomicBool`
that makes a second `start` fail. It fixes mistake 2, but not mistakes 1
and 3, and the state stays invisible in the API.

`MqttHandle` keeps a private field, so only `start` can build one
([C-STRUCT-PRIVATE](https://rust-lang.github.io/api-guidelines/future-proofing.html#c-struct-private)).
The 60 s publish interval and the 180 s message expiry stay constants of
the module: the expiry is three intervals, and making one configurable
without the other would break that link.

### Commands

A device receives commands on `fak/v1/devices/{device_id}/commands/{name}`.
`fak_core::topics` builds the topic (`command_topic`) and reads the name back (`command_name`, `None` for another device, another topic, an empty name or an extra segment).

```rust
pub struct Command { pub name: &'static str, pub payload: Vec<u8> }
```

- The device lists the names it accepts in `network::Config::commands`, a `&'static [&'static str]` that goes to `mqtt::start`.
  `Command::name` is the matching entry of that list, so no `String` is allocated.
- On every Connected, the MQTT thread subscribes to each command topic with QoS 1, then publishes `online`.
  The session is persistent, but a broker restarted without persistence forgets the subscriptions.
- Each subscribe sets the MQTT 5 option "retain handling 2" (`retain_handle = 2` in `esp_mqtt5_subscribe_property_config_t`), so the broker sends no retained message at subscribe time and a retained command never runs again on reconnect.
- A failed subscribe logs a warning and signals the thread again after 1 s, like a failed `online` publish. It gets no fault code: it never stops the device.
- The event callback queues each command (4 at most; when full it drops the new one with a warning). Chunked messages are dropped: commands are small.
  A task reads them with `MqttHandle::receive_command().await`.
- Publishers send commands without retain and with a message expiry.
  The persistent session (`session_expiry_interval` of 300 s) keeps QoS 1 commands sent while the device was offline and delivers them up to 5 minutes late.

### `fak_esp::network`

```rust
#[derive(Clone, Copy)]
pub struct Config<'a> {
    pub wifi: wifi::Credentials<'a>,
    pub sntp_server: &'a str,
    pub broker: mqtt::Broker<'a>,
    /// In units of 0.25 dBm. `None` leaves the driver default.
    pub wifi_max_tx_power: Option<i8>,
    /// The command names the device accepts (section "Commands").
    pub commands: &'static [&'static str],
}

/// What setup hands over: the WiFi driver, the SNTP client, and the MQTT handle.
/// `setup` leaks it, so it can't be dropped.
pub struct Network {
    /// Derived from the station MAC, used in every topic.
    pub device_id: DeviceId,
    pub wifi: EspWifi<'static>,
    pub mqtt: mqtt::MqttHandle,
    _sntp: EspSntp<'static>,
}

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("connecting to WiFi")]
    Wifi(#[source] wifi::WifiError),
    #[error("reading the WiFi station MAC address")]
    Mac(#[source] EspError),
    #[error("syncing time over SNTP")]
    Sntp(#[source] sntp::SntpError),
    #[error("connecting to the MQTT broker")]
    Mqtt(#[source] mqtt::MqttError),
}

impl SetupError {
    /// The code the display shows for this failure.
    #[must_use]
    pub fn fault(&self) -> Fault; // Wifi(e) => e.fault(), Mac(_) => E-20, Sntp(e) => e.fault(), Mqtt(e) => e.fault()
}

pub fn setup(config: &Config<'_>, modem: Modem<'static>, sysloop: EspSystemEventLoop, nvs: Option<EspDefaultNvsPartition>)
    -> Result<&'static mut Network, SetupError>;
```

This replaces `SetupFailure`, `connect_wifi`, `connect_mqtt`, and
`setup_network` in `main.rs:59-137`. The fault code moves from a struct
field into a method, because the variant already says which step failed.
The 30 s SNTP and MQTT timeouts move with it as private constants.
`main.rs` still decides what to do with a `SetupError`: show
`err.fault()` and restart.

### `fak_esp::display`

```rust
pub trait Draw: NumericScreen {
    type Error: core::fmt::Debug;
    async fn show(&mut self, readout: Readout<Self::Number>) -> Result<(), Self::Error>;
}

pub async fn display_loop<S: Draw>(gauge: &dyn Gauge, screen: &mut S);

/// Draws `readout` once, outside the task array, and logs a failure. For setup faults.
pub fn show_blocking<S: Draw>(screen: &mut S, readout: Readout<S::Number>);
```

`show_blocking` is today's `show_on_display` (`main.rs:53-57`), made
generic.

`async fn` in a public trait triggers the `async_fn_in_trait` lint (warn by
default), because callers can't require the returned future to be `Send`.
The gate turns warnings into errors. Every caller here runs the future on
one thread under `block_on`, so `Send` is never needed. The trait carries
`#[expect(async_fn_in_trait, reason = "...")]`. If the lint doesn't fire on
this toolchain, `#[expect]` itself warns (`unfulfilled_lint_expectations`)
and the attribute goes.

### `fak_esp::display::tm1637` (feature `tm1637`)

```rust
pub type Tm1637Display = TM1637<4, Async, PinDriver<'static, Output>, PinDriver<'static, Output>, embassy_time::Delay>;

#[derive(Debug, thiserror::Error)]
pub enum DisplayError {
    #[error("setting up the TM1637 CLK pin")]
    ClkPin(#[source] EspError),
    #[error("setting up the TM1637 DIO pin")]
    DioPin(#[source] EspError),
    #[error("initializing the TM1637: {0:?}")]
    Init(tm1637_embedded_hal::Error<GpioError>),
}

impl DisplayError {
    /// `ClkPin` is `E-50`, `DioPin` is `E-51`, `Init` is `E-52`. None of them reaches the display.
    #[must_use]
    pub fn fault(&self) -> Fault;
}

pub struct Tm1637Screen(Tm1637Display);

impl Tm1637Screen {
    pub async fn new(clk: impl OutputPin + 'static, dio: impl OutputPin + 'static, brightness: Brightness) -> Result<Self, DisplayError>;
}
impl Draw for Tm1637Screen { type Error = tm1637_embedded_hal::Error<GpioError>; /* ... */ }
```

- The name changes from `TM1637Screen` to `Tm1637Screen`: in `UpperCamelCase`,
  "acronyms and contractions of compound words count as one word"
  ([C-CASE](https://rust-lang.github.io/api-guidelines/naming.html#c-case)).
- `new` takes the two pins by value and builds the `PinDriver`s and the
  `TM1637Builder` itself, so `main.rs` loses lines 149-161. Taking the pin
  types by value is the ownership model of `esp-idf-hal`:
  `PinDriver::output<T: OutputPin + 'd>(pin: T)` (`src/gpio.rs:623`).
- `Init` has no `#[source]`: `tm1637_embedded_hal::Error` implements
  `Debug` only (`src/error.rs:1-11`), not `Error`, so it can't be a source.
  The message prints it with `{0:?}`, which is what `main.rs:160` does with
  `anyhow!("{e:?}")` today.
- `Brightness` is part of the signature, so `fak-esp` re-exports it:
  `pub use tm1637_embedded_hal::Brightness;`. The device then doesn't need
  `tm1637-embedded-hal` as a dependency of its own.

### `fak_esp::moisture` (feature `moisture`)

`MoistureSensor`, `MoistureGauge`, and `Sample` move unchanged, except:

- `MoistureSensor::new` returns `Result<Self, MoistureError>` instead of
  `anyhow::Result`.
- `sample` returns a private `SampleError` (ADC read or clock read). A
  failed sample doesn't stop the device: `run` logs it and stores `None`
  (`src/moisture_sensor.rs:138-145`). It never needs a code, so it stays
  out of the public API.

```rust
#[derive(Debug, thiserror::Error)]
pub enum MoistureError {
    #[error("setting up the moisture sensor's ADC channel")]
    Channel(#[source] EspError),
}

impl MoistureError {
    /// `E-56`.
    #[must_use]
    pub fn fault(&self) -> Fault;
}

#[derive(Debug, thiserror::Error)]
enum SampleError {
    #[error("reading the ADC")]
    Adc(#[from] EspError),
    #[error("reading the system clock")]
    Clock(#[from] std::time::SystemTimeError),
}
```

`#[from]` fits `SampleError` and nowhere else: `?` on an `EspError` has
exactly one meaning in `sample`. In the public enums the same `EspError`
type comes from several steps, so their variants are built by hand with
`map_err` to keep the step, and its code.

### What `main.rs` keeps

```rust
mod config;

const MOISTURE_SENSOR_01_CALIBRATION: Calibration = /* unchanged */;
const DEBUG_TARGETS: &[&str] = &["lector_humedad"];
const WIFI_MAX_TX_POWER: i8 = 30;

const NETWORK: network::Config<'static> = network::Config {
    wifi: wifi::Credentials { ssid: config::WIFI_SSID, password: config::WIFI_PASSWORD },
    sntp_server: config::SNTP_SERVER,
    broker: mqtt::Broker { host: config::MQTT_HOST, port: config::MQTT_PORT, password: config::MQTT_PASSWORD },
    // The Super Mini antenna workaround: 30, so 7 dBm after the driver rounds it.
    wifi_max_tx_power: Some(WIFI_MAX_TX_POWER),
    commands: &[],
};

const PUBLISH_INTERVAL: Duration = Duration::from_secs(60);

/// Why a task stopped. Tasks run forever; ending is a fault.
struct TaskExit { fault: Fault, reason: anyhow::Error }

async fn wifi_task(wifi: &mut EspWifi<'static>) -> TaskExit {
    let Err(e) = wifi::monitor(wifi).await;
    TaskExit { fault: e.fault(), reason: e.into() }
}

fn main() {
    esp_idf_svc::sys::link_patches();
    logging::install();

    let peripherals = Peripherals::take()
        .unwrap_or_else(|e| restart::fail_early(Fault::Boot(BootFault::Peripherals), &anyhow::Error::new(e).context("taking the peripherals")));
    let mut screen = block_on(Tm1637Screen::new(peripherals.pins.gpio5, peripherals.pins.gpio6, Brightness::L5))
        .unwrap_or_else(|e| restart::fail_early(e.fault(), &anyhow::Error::from(e)));
    display::show_blocking(&mut screen, Readout::NoReading);

    // From here on, every failure shows its code.
    if let Err(e) = logging::set_debug_targets(logging::MODULES.iter().chain(DEBUG_TARGETS).copied()) {
        restart::fail(&mut screen, e.fault(), &anyhow::Error::from(e));
    }
    log::info!("Welcome to lector humedad!");
    log::info!("MQTT host: {}", config::MQTT_HOST);
    log::info!("WiFi SSID: {}", config::WIFI_SSID);

    let sysloop = EspSystemEventLoop::take()
        .unwrap_or_else(|e| restart::fail(&mut screen, Fault::Boot(BootFault::EventLoop), &anyhow::Error::new(e).context("taking the system event loop")));
    let nvs = EspDefaultNvsPartition::take()
        .unwrap_or_else(|e| restart::fail(&mut screen, Fault::Boot(BootFault::Nvs), &anyhow::Error::new(e).context("taking the default NVS partition")));
    // `setup` leaks the `Network`, so WiFi, SNTP and MQTT stay up.
    let net = network::setup(&NETWORK, peripherals.modem, sysloop, Some(nvs))
        .unwrap_or_else(|e| restart::fail(&mut screen, e.fault(), &anyhow::Error::from(e)));

    let adc1 = adc::adc1(peripherals.adc1)
        .unwrap_or_else(|e| restart::fail(&mut screen, e.fault(), &anyhow::Error::from(e)));
    let moisture_gauge = LatestGauge::new("moisture-01");
    let mut moisture_sensor = MoistureSensor::new(MOISTURE_SENSOR_01_CALIBRATION, peripherals.pins.gpio0, &adc1, Duration::from_millis(100))
        .unwrap_or_else(|e| restart::fail(&mut screen, e.fault(), &anyhow::Error::from(e)));
    let gauges: [&dyn Gauge; 1] = [&moisture_gauge];

    let exit = {
        let tasks: [Pin<Box<dyn Future<Output = TaskExit> + '_>>; 4] = [
            Box::pin(async { moisture_sensor.run(&moisture_gauge).await; ended(TaskFault::Sensor) }),
            Box::pin(async { display::display_loop(&moisture_gauge, &mut screen).await; ended(TaskFault::Display) }),
            Box::pin(async { mqtt::publish_loop(&gauges, &net.mqtt, PUBLISH_INTERVAL).await; ended(TaskFault::Publish) }),
            Box::pin(wifi_task(&mut net.wifi)),
        ];
        block_on(select_array(tasks)).0
    };
    // The tasks are dropped here, so `screen` is free again.
    restart::fail(&mut screen, exit.fault, &exit.reason);
}

/// The exit of a task that should never end.
fn ended(fault: TaskFault) -> TaskExit {
    TaskExit { fault: Fault::Task(fault), reason: anyhow::anyhow!("a task that runs forever ended") }
}
```

- `run()` and its `anyhow::Result<Infallible>` go away. Each failure is
  handled where it happens, because each has its own code, and the
  display must be passed to `restart::fail`. `unwrap_or_else` with a closure that
  returns `!` gives the success value back without a `match` per step.
- `TASK_NAMES` goes away: each task's exit carries its own code, so the
  index from `select_array` isn't needed, and the second list that had to
  stay in step with the task array is gone.
- The WiFi monitor no longer restarts from inside the task array. It
  returns its `TaskExit`, `select_array` ends, the other tasks are
  dropped, and `fail` can borrow `screen` to show `E-21`. Before, the
  display task held `screen` while the WiFi task ran, so the link-lost
  restart could only log.
- Whether the async blocks keep `Output = TaskExit` without an annotation
  depends on the never-type fallback of edition 2024. `run` and
  `display_loop` return `()`, so each block ends in a `TaskExit` value and
  the type is fixed. The array's annotation states it anyway.
- `config::MQTT_PORT` becomes a `u16`, parsed at compile time:

  ```rust
  pub const MQTT_PORT: u16 = match u16::from_str_radix(env!("CFG_MQTT_PORT"), 10) {
      Ok(port) => port,
      Err(_) => panic!("CFG_MQTT_PORT is not a u16; build.rs should have caught it"),
  };
  ```

  `u16::from_str_radix` is a `const fn` since Rust 1.82. A `panic!` in a
  `const` initializer is a compile error, so the runtime `.parse()` that
  `connect_mqtt` does today (`main.rs:76`) becomes a build-time check, and
  `NETWORK` can be a `const`. Today a bad port fails inside
  `setup_network` and shows `E-03`; with a `const` it can't reach the
  device at all. `build.rs` keeps its own check and message.
- `nvs` is taken in `main.rs` (section 7, `fak_esp::wifi`), after the
  display is up, so its failure shows `E-04`.
- `src/config.rs` stays. `src/wifi.rs`, `src/sntp.rs`, `src/mqtt.rs`,
  `src/logging.rs`, `src/restart.rs`, `src/display.rs`, and
  `src/moisture_sensor.rs` are gone at the end.
- Every error reaches `restart::fail` or `restart::fail_early` as an `&anyhow::Error`.
  Both take `&dyn Debug`, so the binary keeps `anyhow` and the library doesn't depend on it.
  They log `failed with code E-NN:` followed by the error.
  The derived `Debug` of a `thiserror` enum prints the variant and its
  fields; `anyhow::Error`'s `Debug` prints the messages and the cause
  chain, which is what the log shows today.

## 8. Error codes

### What changes

Today `fak_core::fault::Fault` has three variants (`fak-core/src/fault.rs:5-9`)
and `main.rs` maps whole steps to them: anything in `connect_wifi` is
`E-01`, anything in SNTP is `E-02`, anything in MQTT is `E-03`
(`main.rs:103-130`). Failures outside `setup_network` show no code at all.
After this change every failure that stops the device has its own code,
`E-NN`, and the code says which step failed without the serial log.
A device task with no shared `TaskFault` variant uses a `DeviceFault`.

### Inventory and code table

Every failure in today's `src/` that ends setup or restarts the device.
"Shown" says whether the display can show it. Codes are grouped in tens per
area, with free numbers left in each area for later failures.

Historical, with the old decimal codes: since 2026-12-16 the codes are hex and numbered differently. The current table is `fak-core/src/fault.rs`. The `Today` column points to files before the fak-esp split.

| Code | Area | Failure | Today (`file:line`) | Shown |
|---|---|---|---|---|
| `E-00` | | Not used: a zero reads as "no error". | | |
| `E-01` | Boot | Setting the log levels | `src/logging.rs:20-24`, `main.rs:140` | yes, after the reorder |
| `E-02` | Boot | Taking the peripherals | `main.rs:147` | no |
| `E-03` | Boot | Taking the system event loop | `main.rs:165` | yes |
| `E-04` | Boot | Taking the default NVS partition | `src/wifi.rs:39` | yes, after the move to `main.rs` |
| `E-10` | WiFi | Creating the WiFi driver | `src/wifi.rs:43-44` | yes |
| `E-11` | WiFi | Wrapping the WiFi driver | `src/wifi.rs:47-48` | yes |
| `E-12` | WiFi | SSID longer than 32 bytes | `src/wifi.rs:52` | yes |
| `E-13` | WiFi | Password longer than 64 bytes | `src/wifi.rs:53-55` | yes |
| `E-14` | WiFi | Setting the WiFi configuration | `src/wifi.rs:59-60` | yes |
| `E-15` | WiFi | Starting the WiFi driver | `src/wifi.rs:61` | yes |
| `E-16` | WiFi | Lowering the transmit power | `src/wifi.rs:65-66` | yes |
| `E-17` | WiFi | No association after 5 attempts | `src/wifi.rs:71-73, 89` | yes |
| `E-18` | WiFi | No IP address after 5 attempts | `src/wifi.rs:75, 89` | yes |
| `E-19` | WiFi | Reading the station IP address | `src/wifi.rs:93-97` | yes |
| `E-20` | WiFi | Reading the station MAC address | `main.rs:66-68` | yes |
| `E-21` | WiFi | Link down for 3 minutes (run time) | `src/wifi.rs:132-135` | yes, after the task change |
| `E-30` | SNTP | Starting the SNTP client | `src/sntp.rs:33` | yes |
| `E-31` | SNTP | Clock not synced within 30 s | `src/sntp.rs:43-47` | yes |
| `E-32` | SNTP | Reading the system clock | `main.rs:115-121` | yes |
| `E-40` | MQTT | Creating the MQTT client | `src/mqtt.rs:119` | yes |
| `E-41` | MQTT | Spawning the MQTT thread | `src/mqtt.rs:125-128` | yes |
| `E-42` | MQTT | Broker didn't accept within 30 s | `src/mqtt.rs:133-136`, `main.rs:79` | yes |
| `E-50` | Hardware | TM1637 CLK pin | `main.rs:149-150` | no |
| `E-51` | Hardware | TM1637 DIO pin | `main.rs:151-152` | no |
| `E-52` | Hardware | TM1637 init | `main.rs:159-161` | no |
| `E-55` | Hardware | Creating the ADC1 driver | `main.rs:181` | yes |
| `E-56` | Hardware | Moisture sensor ADC channel | `src/moisture_sensor.rs:94`, `main.rs:192-198` | yes |
| `E-60` | Task | Moisture sensor task ended | `main.rs:204, 209-216` | yes |
| `E-61` | Task | Display task ended | `main.rs:205, 209-216` | yes |
| `E-62` | Task | MQTT publish task ended | `main.rs:206, 209-216` | yes |
| `E-70` to `E-99` | Device | Codes each device defines for its own hardware | | yes |

Free for later shared failures: `E-05` to `E-09`, `E-22` to `E-29`,
`E-33` to `E-39`, `E-43` to `E-49`, `E-53`, `E-54`, `E-57` to `E-59`,
`E-63` to `E-69`. The WiFi monitor task has no "ended" code: its only way
to end is `E-21`.

Mapping from the old codes: `E-01` becomes `E-04` and `E-10` to `E-20`,
`E-02` becomes `E-30` to `E-32`, `E-03` becomes `E-40` to `E-42`.

### What gets no code

- **Build-time failures** can't reach the device: `cfg.toml` rules
  (`build.rs:62-149`), the calibration check (`main.rs:37-40`, a `panic!`
  in a `const`), and the MQTT port (section 7, now a `const`).
- **Panics.** The firmware aborts on panic (`build-std` includes
  `panic_abort`, `.cargo/config.toml:13`), and ESP-IDF restarts the chip
  without passing through `fail`. Today's only `expect` outside
  `const` code is `src/moisture_sensor.rs:109-110`, which can't fire (the
  average of `u16` values fits in a `u16`). A panic handler that shows a
  code is deferred (section 11).
- **Failures that don't stop the device**: a failed sensor read
  (`src/moisture_sensor.rs:124-145`), a failed display write
  (`src/display.rs:73-87`), a failed publish (`src/mqtt.rs:179-218`), a
  failed reconnect (`src/wifi.rs:120-129`). They are logged and retried.
  Runtime faults stay parked, as in the MQTT plan.

### Which codes the display can't show, and why

The boot order moves every step it can after the display init (section 7,
"What `main.rs` keeps"):

1. `logging::install()`: can't fail, so it goes first and every later
   failure is logged.
2. `Peripherals::take()` (`E-02`): the display needs its pins from here.
3. `Tm1637Screen::new` (`E-50` to `E-52`): the display itself.
4. `----` on the display. From here on, every failure shows its code:
   the log levels (`E-01`, moved here from first place), the event loop,
   NVS, network setup, ADC, sensor, and the tasks.

So `E-02`, `E-50`, `E-51`, and `E-52` are logged only. They can't move:
each is a step the display needs. A device without a display shows none
of its codes; the serial log and the MQTT broker (when connected) are what
it has.

### `fak_core::fault::Fault`

```rust
/// Why the device stopped. Shown as `E-NN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Boot(BootFault),         // E-01 to E-09
    Wifi(WifiFault),         // E-10 to E-29
    Sntp(SntpFault),         // E-30 to E-39
    Mqtt(MqttFault),         // E-40 to E-49
    Hardware(HardwareFault), // E-50 to E-59
    Task(TaskFault),         // E-60 to E-69
    Device(DeviceFault),     // E-70 to E-99
}

pub enum BootFault { LogLevels, Peripherals, EventLoop, Nvs }
pub enum WifiFault { CreateDriver, WrapDriver, SsidTooLong, PasswordTooLong, SetConfiguration, StartDriver, TxPower, Associate, IpAddress, IpInfo, Mac, LinkLost }
pub enum SntpFault { Start, Timeout, Clock }
pub enum MqttFault { Client, Thread, BrokerTimeout }
pub enum HardwareFault { DisplayClkPin, DisplayDioPin, DisplayInit, Adc1, MoistureChannel }
pub enum TaskFault { Sensor, Display, Publish }

/// A code a device defines for its own failures, from 70 to 99.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceFault(u8);

impl DeviceFault {
    /// # Errors
    /// `DeviceFaultError::OutOfRange` if `code` is not in `70..=99`.
    pub const fn new(code: u8) -> Result<Self, DeviceFaultError>;
}

impl Fault {
    #[must_use]
    pub const fn code(self) -> u8; // matches each area, then calls its `code`
}
impl fmt::Display for Fault { /* "E-{:02}", unchanged */ }
```

- Each area enum derives `Debug, Clone, Copy, PartialEq, Eq` and has a
  `const fn code(self) -> u8` with one arm per variant and no wildcard,
  plus `pub const ALL: [Self; N]` for the tests. No `as` casts (MQTT plan
  rule): the codes are written in the `match`.
- Host tests in `fak-core`: every code of every area lies in that area's
  range; no two shared codes are equal (collect every `ALL` into a set);
  `Display` gives `E-04`, `E-17`, `E-70`; `DeviceFault::new` accepts 70
  and 99 and rejects 69 and 100.
- **Library errors map without a wildcard.** Each public error enum in
  `fak-esp` has `fn fault(&self) -> Fault` with one arm per variant. A new
  variant breaks the build (E0004) at its `fault()` until it gets a code.
  `SetupError::fault` delegates to the wrapped error's `fault()`.
  `main.rs` names a `Fault` directly only for the steps it runs itself:
  peripherals, event loop, NVS, ADC1, and the task exits.
- **Device codes can't collide with shared ones.** A device never builds
  a shared variant for its own failure; it builds a `DeviceFault`, whose
  constructor rejects anything below 70. Each device is its own binary,
  so two devices may reuse the same `E-7x`. Within one device, the codes
  live in one device `enum` in its crate, with a `const fn fault(self) -> Fault`
  that builds each code once:
  `const PUMP_STUCK: DeviceFault = match DeviceFault::new(70) { Ok(f) => f, Err(_) => panic!("...") };`,
  the same `const` pattern as `MOISTURE_SENSOR_01_CALIBRATION`.
  `lector-humedad` has no device codes yet.
- `Readout::Fault(Fault)` (`fak-core/src/readout.rs`) keeps its shape; the
  TM1637 draws `fault.to_string()`, four characters for every code.

## 9. Library conventions

The user asked that `fak-esp` follow the Rust library conventions, checked
against primary sources. The crate has `publish = false`, one consumer
today, and sits in the same workspace as that consumer. That shapes which
conventions pay off.

### Applied

| Convention | Source | How it applies |
|---|---|---|
| Error types implement `Error`, are `Send + Sync`, and have messages that are "lowercase without trailing punctuation". Never `()` as an error. | [C-GOOD-ERR](https://rust-lang.github.io/api-guidelines/interoperability.html#c-good-err) | Every `*Error` enum derives `thiserror::Error`. Messages follow the existing `.context(..)` texts, which already match. `EspError` and `SystemTimeError` are `Send + Sync`, so `anyhow`'s `?` accepts every one. |
| `thiserror` doesn't appear in the public API. | [thiserror README](https://github.com/dtolnay/thiserror/blob/2.0.21/README.md#details) | The derive writes the same code a hand-written impl would. No re-export needed. |
| Function docs include errors, panics, and safety considerations. | [C-FAILURE](https://rust-lang.github.io/api-guidelines/documentation.html#c-failure) | `# Errors` on every public `Result` function, `# Panics` where `expect` is used. |
| Crate-level docs, and `#![warn(missing_docs)]` for a library. | [rustdoc book, "What to include"](https://doc.rust-lang.org/rustdoc/write-documentation/what-to-include.html) | `lib.rs` starts with `//!` docs: what the crate holds, the feature list, and the "direct dependency" rule from section 5. `#![warn(missing_docs)]`, which the gate makes an error. |
| Features are additive. Document them at the top of `lib.rs`. Use `dep:` for optional dependencies. | [Cargo Book, features](https://doc.rust-lang.org/cargo/reference/features.html#feature-unification) | `tm1637` and `moisture` only add modules. No feature removes or changes code. `tm1637 = ["dep:tm1637-embedded-hal"]` keeps the dependency name from becoming a feature. |
| Feature names are free of placeholder words (`use-`, `with-`). | [C-FEATURE](https://rust-lang.github.io/api-guidelines/naming.html#c-feature) | `tm1637`, `moisture`. |
| Casing conforms to RFC 430: acronyms count as one word. | [C-CASE](https://rust-lang.github.io/api-guidelines/naming.html#c-case) | `TM1637Screen` becomes `Tm1637Screen`. `MqttHandle` already conforms. |
| Structs have private fields. | [C-STRUCT-PRIVATE](https://rust-lang.github.io/api-guidelines/future-proofing.html#c-struct-private) | `MqttHandle`, `Tm1637Screen`, `MoistureGauge`, `MoistureSensor`: private fields, built only by their constructors. `Credentials`, `Broker`, and `Config` are plain data and keep public fields, so `main.rs` can build them as `const`-like literals. |
| Constructors are static inherent methods. | [C-CTOR](https://rust-lang.github.io/api-guidelines/predictability.html#c-ctor) | `Tm1637Screen::new`, `MoistureSensor::new`. |
| Functions with a clear receiver are methods. | [C-METHOD](https://rust-lang.github.io/api-guidelines/predictability.html#c-method) | `mqtt::wait_connected` becomes `MqttHandle::wait_connected`. |
| Arguments convey meaning through types. | [C-CUSTOM-TYPE](https://rust-lang.github.io/api-guidelines/type-safety.html#c-custom-type) | `Credentials` and `Broker` instead of three or four loose `&str` in a row, where swapping two compiles. |
| All public types implement `Debug`. | [C-DEBUG](https://rust-lang.github.io/api-guidelines/debuggability.html#c-debug) | Derived on every error and on `MoistureGauge`. `MqttHandle` and `Tm1637Screen` get a hand-written `Debug` with `finish_non_exhaustive()`. Three kinds of type get none: `Network` holds `EspWifi` and `EspSntp`, which don't implement `Debug` (`esp-idf-svc` `src/wifi.rs:1875`); `Credentials`, `Broker`, and `Config` hold passwords, and a derived `Debug` would print them. |
| Drivers take the peripheral by value; the application owns the singletons. | [Embedded Rust book, singletons](https://docs.rust-embedded.org/book/peripherals/singletons.html); `esp-idf-hal` `PinDriver::output` (`src/gpio.rs:623`), `EspWifi::new` (`esp-idf-svc` `src/wifi.rs:1885`) | `Tm1637Screen::new` takes pins. `wifi::connect` and `network::setup` take `Modem` and the NVS partition. `Peripherals::take()` stays in `main.rs`. |
| Libraries use `embassy_time` "in a driver-agnostic way". Only one time driver per program. | [`embassy-time` README, "Global time driver"](https://github.com/embassy-rs/embassy/tree/main/embassy-time#global-time-driver) (locked copy: `README.md:15-22`) | `fak-esp` depends on `embassy-time` without `generic-queue-*`, and on `esp-idf-svc` without `embassy-time-driver` or `critical-section`. The firmware picks them. |
| Lint settings inherited from the workspace. | [Cargo Book, `[workspace.lints]`](https://doc.rust-lang.org/cargo/reference/workspaces.html#the-lints-table) | `let_underscore_drop` and `clippy::undocumented_unsafe_blocks` in `[workspace.lints]`. The second turns the project's "every `unsafe` has a `// SAFETY:`" rule into a check, now that `unsafe` lives in a library. |
| Shared dependency versions in one place. | [Cargo Book, `[workspace.dependencies]`](https://doc.rust-lang.org/cargo/reference/workspaces.html#the-dependencies-table) | Section 4. |
| Re-export a dependency's type when it is part of your signatures. | `esp-idf-svc` re-exports `esp-idf-hal` and `esp-idf-sys` (`src/hal.rs:1`, `src/sys.rs:1`); [C-REEXPORT-PAC](https://docs.rust-embedded.org/book/design-patterns/hal/interoperability.html#c-reexport-pac) | Only `Brightness` (section 7). |

### Deliberately skipped

| Convention | Source | Why not here |
|---|---|---|
| `#[non_exhaustive]` on public enums, so adding a variant isn't a breaking change. | [Cargo Book, SemVer](https://doc.rust-lang.org/cargo/reference/semver.html#enum-variant-new) | The only consumer is in the same workspace and moves in the same commit. A wildcard arm in `main.rs` would hide a new variant; without the attribute the compiler lists every `match` to fix (E0004), the same check the `Fault` task relied on. |
| SemVer versioning and release notes. | [C-RELNOTES](https://rust-lang.github.io/api-guidelines/documentation.html#c-relnotes), [Cargo Book, SemVer](https://doc.rust-lang.org/cargo/reference/semver.html) | `publish = false`, path dependency. The version stays `0.1.0`. Revisit if `fak-esp` moves to its own repository and devices pin it with `git` and `rev`. |
| Full `Cargo.toml` metadata (license, keywords, categories, documentation). | [C-METADATA](https://rust-lang.github.io/api-guidelines/documentation.html#c-metadata) | Only `description` and `repository`, which the firmware already has. They feed crates.io, which isn't used. |
| Permissive license. | [C-PERMISSIVE](https://rust-lang.github.io/api-guidelines/necessities.html#c-permissive) | Not published. The repository has no license yet; that is the user's call, outside this change. |
| Public dependencies of a stable crate are stable. | [C-STABLE](https://rust-lang.github.io/api-guidelines/necessities.html#c-stable) | `fak-esp` exposes `esp-idf-svc` 0.x types (`EspWifi`, `Modem`, `EspError`) everywhere. There is no stable alternative, and the crate isn't stable either. |
| Every item has a rustdoc example that runs. | [C-EXAMPLE](https://rust-lang.github.io/api-guidelines/documentation.html#c-example), [C-QUESTION-MARK](https://rust-lang.github.io/api-guidelines/documentation.html#c-question-mark) | Doc-tests of `fak-esp` would build for RISC-V and need the board. The gate runs host tests only (`cargo test-core`). The crate docs carry one example, marked `no_run`, that shows the boot sequence; it is not executed. Pure logic that deserves a running example belongs in `fak-core`, where doc-tests run. |
| `free` or `release` method that returns the peripherals. | [C-FREE](https://docs.rust-embedded.org/book/design-patterns/hal/interoperability.html#c-free) | The device never gives a pin or the modem back: every driver lives until restart. Add it when a device needs to reconfigure a pin at run time. |
| Sealed traits. | [C-SEALED](https://rust-lang.github.io/api-guidelines/future-proofing.html#c-sealed) | `Draw` is meant to be implemented by devices for their own screens. |
| `forbid(unsafe_code)`. | (`fak-core` convention) | `wifi` and `mqtt` call ESP-IDF C functions. `undocumented_unsafe_blocks` covers the documentation part instead. |
| Re-export `fak-core` and `esp-idf-svc` from `fak-esp`. | [C-REEXPORT-PAC](https://docs.rust-embedded.org/book/design-patterns/hal/interoperability.html#c-reexport-pac) | The firmware must depend on `esp-idf-svc` directly (section 6) and on `fak-core` as a build dependency. With path dependencies in one workspace, the versions can't diverge, so a re-export adds a second import path and nothing else. |

## 10. Gate and tests

- The gate stays `devenv test --no-tui`. `cargo clippy --workspace
  --all-targets --all-features` covers `fak-esp` with both features.
- **New gate line** (`devenv.nix` `enterTest`):
  `cargo clippy -p fak-esp --no-default-features --locked -- -D warnings`.
  It compiles the one combination `--all-features` never builds: a device
  that enables neither feature. Selecting one package means Cargo resolves
  only that package's features, so the firmware's `features = [..]` doesn't
  leak in.
- `fak-esp` has no host tests. Its pure decisions already live in
  `fak-core` (`link`, `readout`, `topics`, `payload`, `fault`). Anything new
  that can be pure goes there, under the boundary rule of the workspace
  split spec.

## 11. Out of scope and open points

- **Future devices (decided).** They live in this repository and this
  workspace, one binary crate each. `lector-humedad` stays the root
  package for now. What the second device's plan has to solve, from the
  sources read for this spec:
  - esp-idf-sys reads its configuration and the root package's
    `extra_components` from the root package, or from the package named
    by `ESP_IDF_SYS_ROOT_CRATE` (`build/config.rs:125-133`). A device that
    is not the root package builds with `ESP_IDF_SYS_ROOT_CRATE=<name>`.
  - `sdkconfig.defaults` is read from the workspace directory, so every
    device shares it unless its build sets `ESP_IDF_SDKCONFIG_DEFAULTS`.
  - Each device depends on `fak-esp` directly (section 5) and on
    `esp-idf-svc` directly, with its own `build.rs` (section 6).
  - Each device has its own `cfg.toml`, `config.rs`, and `E-70` to `E-99`.
  - Whether `lector-humedad` then moves into a subdirectory under a
    virtual workspace is that plan's question.
- **Shared `cfg.toml` checks** in `fak_core` (section 6). Deferred until a
  second device has a `build.rs` to share them with.
- **Runtime faults** (a dead MQTT thread, a display that stops) stay parked,
  as in the MQTT plan.
- **A panic handler that shows a code** before the restart (section 8).

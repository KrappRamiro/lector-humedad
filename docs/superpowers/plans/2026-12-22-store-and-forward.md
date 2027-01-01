# Store-and-forward Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every reading reaches the broker once (deduplicated by `(boot, seq)`) with the right `ts`, across broker, WiFi and internet outages and reboots, by journaling readings to a LittleFS partition and draining them as backlog.

**Architecture:** Pure logic (line format, time fixing, journal with cursor, health) lives in `fak-core` with host tests against an in-memory file fake. `fak-esp::store` owns the LittleFS mount and a thread that appends batches and talks to the MQTT thread only through channels. Boot no longer waits for WiFi, SNTP or the broker; the display shows link codes instead.

**Tech Stack:** Rust std on ESP-IDF v6.1, esp-idf-svc 0.54.2, esp-idf-hal 0.48.0, esp-mqtt 1.1.0, `joltwallet/littlefs` 1.23, embassy-sync channels, thiserror.

**Spec:** `docs/superpowers/specs/2026-12-22-store-and-forward-design.md`

## Global Constraints

- Imports through `esp_idf_svc::hal::...` and `esp_idf_svc::sys::...`; no new direct dependency on esp-idf-hal or esp-idf-sys.
- Typed errors with `thiserror`; public `fak-esp` functions return typed errors; anyhow only for restart reasons.
- Every new public `fak-esp` error implements `HasFault`.
- `MIN_VALID_TS = 1_796_083_200` (2026-12-01T00:00:00Z).
- Partition `readings` at `0x390000`, size `0x70000`, mounted at `/store`.
- Segments: `/store/seg-NNNNNNNN.log` (8 decimal digits), 256 readings each; cursor in `/store/cursor`.
- NVS namespace `fak_store`, keys `boot`, `dropped_full`, `dropped_untimed`.
- Store input channel: 4 batches. Live channel: 16 readings. Store thread stack: 6144 bytes.
- Cursor rewrite: every 32 moves, and when a drain that sent at least one reading ends.
- Journal full: above 75 % of the partition, delete the oldest segment.
- Backlog topic: `fak/v1/devices/{device_id}/readings/{name}/backlog`, QoS 1, no retain, no expiry, one in flight, 10 s timeout.
- An ack counts only with `reason_code < 0x80`; live map entries and the drain's skip list cover 120 s.
- Display: a link down for more than 5 minutes alternates reading 4 s, code 2 s; order `E-18` (WiFi down, `E-1B` until Task 7 renumbers it), `E-32`, `E-21`.
- New codes `E-58` `StorageMount`, `E-59` `StorageWrite`, `E-5A` `StorageThread`, `E-5B` `StorageBootId`, each with a row in `docs/error-codes.md`.
- Board, never "station". No em dashes and no Latin abbreviations in code comments and docs.
- Every `fak-esp` doctest is `no_run`.

## Review Focus

1. A PUBACK with a refusal code (`0x87`, ACL) must not delete a reading: Task 9 tests the ack filter.
2. A Core Reset during an outage must keep the outage's readings and fix their `ts`: Task 3 tests the `Continued` chain, and board test 3 checks the reset reason.
3. A reading sampled before the SNTP sync and appended after it must not be published with a 1970 `ts`: Task 3 tests `raw_ts < MIN_VALID_TS` after the anchor.
4. A torn last line after a power cut must not stop the journal from opening: Task 4 tests a truncated line.
5. More gauges than the old channel size (9 gauges in one tick) must all be stored: Task 4 tests a 9-reading batch.

---

### Task 1: Partition table, flash size and LittleFS component

**Files:**
- Create: `partitions.csv`
- Modify: `.cargo/config.toml` (runner), `devenv.nix` (`check-firmware-size`), `sdkconfig.defaults`, `fak-esp/Cargo.toml` (`extra_components`), `CLAUDE.md` (Hardware: flash layout line)

- [ ] **Step 1: Check the flash size on the board**

Run: `espflash board-info` (board on USB).
Expected: `Flash size: 4MB`. If it shows less, stop: the table in the spec doesn't fit.

- [ ] **Step 2: Write `partitions.csv`** with the six rows of spec section 5, exactly.

- [ ] **Step 3: Config**

`sdkconfig.defaults`: add `CONFIG_ESPTOOLPY_FLASHSIZE_4MB=y` and `CONFIG_MQTT_MSG_ID_INCREMENTAL=y`, each with a one-sentence comment.
`.cargo/config.toml`: runner `espflash flash --monitor --partition-table partitions.csv`.
`devenv.nix`: `check-firmware-size` passes `--partition-table partitions.csv` to `espflash save-image`, which fails when the app doesn't fit in `ota_0`, and loses its own byte limit.
`fak-esp/Cargo.toml`: second `[[package.metadata.esp-idf-sys.extra_components]]` with `remote_component = { name = "joltwallet/littlefs", version = "1.23" }`.

- [ ] **Step 4: Rebuild**

Run: `touch sdkconfig.defaults && cargo build && cargo build --release`
Expected: both build. `target/riscv32imc-esp-espidf/debug/build/esp-idf-sys/*/out/main/idf_component.yml` lists `espressif/mqtt` and `joltwallet/littlefs`; the built `sdkconfig` has `CONFIG_ESPTOOLPY_FLASHSIZE="4MB"` and `CONFIG_MQTT_MSG_ID_INCREMENTAL=y`.

- [ ] **Step 5: Flash once with otadata erased**

Run: `espflash flash --partition-table partitions.csv --erase-parts otadata target/riscv32imc-esp-espidf/debug/lector-humedad`, then read the serial log (CLAUDE.md, "Debugging on the device").
Expected: the bootloader loads `ota_0` at `0x10000` and the device boots as before.

- [ ] **Step 6: Gate, review, commit** (`build: add a partition table with OTA slots and a readings partition`)

### Task 2: Payload with reading ID and loss counters

**Files:**
- Modify: `fak-core/src/payload.rs`, `fak-core/src/topics.rs`

**Interfaces:**
- Produces: `fak_core::journal::ReadingId { pub boot: u32, pub seq: u32 }` (`#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]`, defined in a new `fak-core/src/journal.rs` with only this type for now, `pub mod journal;` in `lib.rs`).
- Produces: `payload::reading(reading: &Reading, id: ReadingId) -> String`, `payload::online(ts: u64, counters: LossCounters) -> String`, `payload::LossCounters { pub dropped_full: u32, pub dropped_untimed: u32 }` (`Default`, `Clone`, `Copy`).
- Produces: `Topics::backlog(&self, name: &str) -> String`.

- [ ] **Step 1: Failing tests**

```rust
#[test]
fn reading_payload_carries_the_id() {
    let r = Reading { value: Value::Integer(42), ts: FIXTURE_TS };
    let id = ReadingId { boot: 17, seq: 305 };
    assert_eq!(reading(&r, id), r#"{ "value": 42, "ts": 1082728800, "boot": 17, "seq": 305 }"#);
}

#[test]
fn online_payload_carries_the_counters() {
    let c = LossCounters { dropped_full: 3, dropped_untimed: 1 };
    assert_eq!(online(FIXTURE_TS, c),
        r#"{ "state": "online", "ts": 1082728800, "dropped_full": 3, "dropped_untimed": 1 }"#);
}
```

In `topics.rs`: `backlog_topic_layout` asserting `topics.backlog("moisture-01")` ends with `/readings/moisture-01/backlog` and starts like `topics.reading("moisture-01")`.
Update the existing payload tests and the module doctest to the new signatures; the module docs say consumers drop duplicates by `(boot, seq)`.

- [ ] **Step 2: Run** `cargo test-core`; expected: compile errors for the missing items.
- [ ] **Step 3: Implement** the three functions and the struct.
- [ ] **Step 4: Run** `cargo test-core`; expected: PASS. The device crate doesn't build yet (callers of `payload::reading` and `online` in `fak-esp/src/mqtt.rs`): update those two calls with `ReadingId { boot: 0, seq: 0 }` and `LossCounters::default()` and a `// TODO(#17): real ID and counters (Task 9)` so the gate builds.
- [ ] **Step 5: Gate, review, commit**

### Task 3: Line format and time fixing

**Files:**
- Modify: `fak-core/src/journal.rs`

**Interfaces:**
- Produces:
  - `pub const MIN_VALID_TS: u64 = 1_796_083_200;`
  - `pub enum Entry { Reading { id: ReadingId, final_ts: bool, raw_ts: u64, name: String, value: Value }, Anchor { boot: u32, offset: i64 }, Continued { boot: u32, prev_boot: u32 } }`
  - `impl Entry { pub fn to_line(&self) -> String; pub fn parse(line: &str) -> Result<Entry, ParseError> }`; `#[derive(Debug, thiserror::Error)] pub enum ParseError` with one variant per malformed part.
  - `pub enum ResetKind { RtcContinued, RtcMayBeReset }`
  - `pub fn anchor_offset(now_wall: u64, raw_at_mount: u64, elapsed_secs: u64) -> i64`
  - `pub fn is_final(appended_after_anchor: bool, raw_ts: u64) -> bool`
  - `pub struct Timeline` with `pub fn new(current_boot: u32) -> Self`, `pub fn record(&mut self, entry: &Entry)` (keeps only anchors and continuations), `pub fn placement(&self, id: ReadingId, final_ts: bool, raw_ts: u64) -> Placement`.
  - `pub enum Placement { Ready(u64), Pending, Unplaceable }`

Lines are exactly `R <boot> <seq> <final> <raw_ts> <name> <value>`, `A <boot> <offset>`, `C <boot> <prev_boot>`; `<value>` is `i<n>` or `b0`/`b1`, matched without a `_` arm.

`placement` rules (spec section 7): `final_ts` gives `Ready(raw_ts)`; an anchor for `id.boot` gives `Ready(raw_ts + offset)`; else follow `Continued { boot: next, prev_boot: id.boot }` to `next` and repeat; a chain that reaches `current_boot` with no anchor gives `Pending`; a chain that ends before `current_boot` gives `Unplaceable`.

- [ ] **Step 1: Failing tests**

- `line_round_trip`: every `Entry` shape, `Value::Integer(-5)`, `Value::Bool(true)`, `parse(to_line(e)) == e`.
- `truncated_line_is_an_error`: `Entry::parse("R 17 305 1 17960")` is `Err`.
- `final_reading_is_ready_as_is`: `placement(id, true, 1_796_100_000) == Ready(1_796_100_000)`.
- `anchor_fixes_its_boot_only`: anchor `{boot: 5, offset: 1_796_000_000}`; boot 5 `raw 60` gives `Ready(1_796_000_060)`; boot 4 `raw 60` with no chain gives `Unplaceable` (current boot 6).
- `chain_carries_the_offset_back`: current boot 8, anchor on 8, `Continued{8,7}`, `Continued{7,6}`; boot 6 `raw 100` gives `Ready(100 + offset)`.
- `broken_chain_is_unplaceable`: current 8, anchor on 8, `Continued{8,7}` only; boot 6 gives `Unplaceable`, boot 7 gives `Ready`.
- `current_boot_without_anchor_is_pending`.
- `pre_sync_sample_after_anchor_is_not_final`: `is_final(true, 120) == false`, `is_final(true, MIN_VALID_TS) == true`, `is_final(false, MIN_VALID_TS + 1) == false`.
- `second_anchor_of_a_boot_is_ignored`: two `Anchor` entries for boot 5; `placement` uses the first.
- `anchor_offset_is_the_sync_jump`: `anchor_offset(1_796_000_300, 200, 100) == 1_796_000_000`; and a near-zero jump after a Core Reset: `anchor_offset(1_796_000_310, 1_796_000_200, 100) == 10`.

- [ ] **Step 2: Run** `cargo test-core journal`; expected: FAIL (missing items).
- [ ] **Step 3: Implement** the items above.
- [ ] **Step 4: Run** `cargo test-core journal`; expected: PASS.
- [ ] **Step 5: Gate, review, commit**

### Task 4: The journal over a file trait

**Files:**
- Modify: `fak-core/src/journal.rs` (or split `journal/format.rs`, `journal/time.rs`, `journal/store.rs` if the file passes about 600 lines)

**Interfaces:**
- Consumes: Task 3.
- Produces:
  - `pub struct Position { pub segment: u32, pub line: u32 }` (`Ord`).
  - `pub trait JournalFiles { type Error: std::error::Error + Send + Sync + 'static; fn segments(&mut self) -> Result<Vec<u32>, Self::Error>; fn read_lines(&mut self, segment: u32) -> Result<Vec<String>, Self::Error>; fn append_lines(&mut self, segment: u32, lines: &[String]) -> Result<(), Self::Error> /* writes and syncs */; fn delete_segment(&mut self, segment: u32) -> Result<(), Self::Error>; fn read_cursor(&mut self) -> Result<Option<Position>, Self::Error>; fn write_cursor(&mut self, at: Position) -> Result<(), Self::Error>; fn usage(&mut self) -> Result<(usize, usize), Self::Error> /* (used, total) bytes */; }`
  - `pub struct Ready { pub id: ReadingId, pub name: String, pub value: Value, pub ts: u64 }`
  - `pub struct Journal<F: JournalFiles>` with:
    - `pub fn open(files: F, boot: u32, prev_boot: Option<u32>, reset: ResetKind) -> Result<(Self, Opened), JournalError<F::Error>>`: reads anchors and continuations, writes `Continued { boot, prev_boot }` when `reset` is `RtcContinued` and `prev_boot` is `Some`, acknowledges every `Unplaceable` reading and reports it.
    - `pub struct Opened { pub dropped_untimed: u32, pub untimed_by_boot: Vec<(u32, u32)> }`
    - `pub fn append(&mut self, batch: &[(&str, Reading)]) -> Result<Vec<Ready>, JournalError<F::Error>>`: assigns `seq`, writes one `append_lines` call per batch, returns the final ones (for live).
    - `pub fn anchor(&mut self, offset: i64) -> Result<(), JournalError<F::Error>>`
    - `pub fn ack(&mut self, id: ReadingId) -> Result<(), JournalError<F::Error>>`
    - `pub fn next_ready(&mut self, skip: &[ReadingId]) -> Result<Option<Ready>, JournalError<F::Error>>`: keeps its read position between calls.
    - `pub fn drain_ended(&mut self) -> Result<(), JournalError<F::Error>>`: writes the cursor if the drain sent anything, and moves the reader back to the cursor, so skipped or timed-out readings come back on the next drain.
    - `anchor` ignores every call after the first of a boot: SNTP resyncs every hour (`CONFIG_LWIP_SNTP_UPDATE_DELAY=3600000`) and only the first sync is the jump to fix.
    - `pub fn take_dropped_full(&mut self) -> u32`: readings lost to the 75 % rule since the last call.
  - `#[derive(Debug, thiserror::Error)] pub enum JournalError<E> { Files(#[source] E), ... }`
  - `#[cfg(test)] struct MemFiles` with an optional "fail after N appends" switch and a fixed `total`.

- [ ] **Step 1: Failing tests** (all against `MemFiles`)

- `appended_batch_is_one_write`: a 9-reading batch makes one `append_lines` call and 9 `R` lines with `seq` 0 to 8.
- `segment_rolls_at_256`.
- `ack_moves_cursor_in_journal_order`: ack `seq` 2, then 0, then 1; cursor ends after 2.
- `cursor_written_every_32_moves`: 31 acks write nothing, the 32nd writes; `drain_ended` after a drain writes.
- `fully_acked_segment_is_deleted`.
- `next_ready_skips_listed_and_pending`: returns the oldest ready unacknowledged reading, skips IDs in `skip`, never returns `Pending`.
- `reopen_resends_after_stale_cursor`: reopen with the cursor of 31 acks ago; `next_ready` returns those readings again (duplicates by design).
- `torn_last_line_is_skipped`: a segment whose last line is `"R 3 4 1 17"` opens, and the reading before it is still returned.
- `unanchored_old_boot_is_dropped_and_counted`: boot 6 provisional readings, then open boot 7 with `RtcMayBeReset`; `Opened.dropped_untimed == count`, they are never returned.
- `core_reset_keeps_old_boot`: same with `RtcContinued`; after `anchor` in boot 7 they are returned with `ts = raw + offset`.
- `drain_ended_rewinds_to_the_cursor`: `next_ready` with a reading in `skip`, then `drain_ended`; the next `next_ready` returns that reading again.
- `full_journal_drops_oldest_segment`: `usage` above 75 %; the oldest segment is deleted and `take_dropped_full` returns its unacknowledged count.
- `write_error_surfaces`: `MemFiles` failing; `append` returns `Err(JournalError::Files(_))`.

- [ ] **Step 2: Run** `cargo test-core journal`; expected: FAIL.
- [ ] **Step 3: Implement**. Keep in RAM only the timeline (anchors, continuations), the acknowledged IDs after the cursor, and the reader's position; never all IDs of the journal.
- [ ] **Step 4: Run** `cargo test-core`; expected: PASS.
- [ ] **Step 5: Gate, review, commit**

### Task 5: Storage error codes

**Files:**
- Modify: `fak-core/src/fault.rs`, `docs/error-codes.md`

**Interfaces:**
- Produces: `HardwareFault::{StorageMount, StorageWrite, StorageThread, StorageBootId}` with codes `0x58`, `0x59`, `0x5A`, `0x5B`.

- [ ] **Step 1: Failing test** `storage_codes`: the four codes above, and `all_in(storage, 0x58..=0x5F)` next to the display, ADC and buzzer range asserts.
- [ ] **Step 2: Run** `cargo test-core fault`; expected: FAIL.
- [ ] **Step 3: Add** the variants (doc comment `/// ..., E-58.` like the others) and the four rows from spec section 11 to `docs/error-codes.md`; update the module table line for the hardware block.
- [ ] **Step 4: Run** `cargo test-core`; expected: PASS, including the rows test.
- [ ] **Step 5: Gate, review, commit**

### Task 6: The store in fak-esp

**Files:**
- Create: `fak-esp/src/store.rs`
- Modify: `fak-esp/src/lib.rs` (`pub mod store;`, no feature), `fak-esp/src/logging.rs` (`MODULES`), `fak-esp/src/boot.rs`

**Interfaces:**
- Consumes: Tasks 3 to 5.
- Produces:
  - `pub fn start(nvs: EspDefaultNvsPartition) -> Result<(StoreHandle, StoreLink), StoreError>`
  - `pub fn boot::store(screen, buzzer, nvs: EspDefaultNvsPartition) -> (StoreHandle, StoreLink)`: calls `store::start` (failure `restart::fail`). `main.rs` gets the partition from `boot::nvs`, which exists since 2027-01-01, and passes a clone.
  - `#[derive(Clone)] pub struct StoreHandle` with `pub fn append(&self, batch: Vec<(&'static str, Reading)>)`, `pub fn sntp_synced(&self)` (callable from the SNTP callback, never blocks), `pub fn failed(&self) -> impl Future<Output = Result<Infallible, StoreError>> + '_` (it only ends with an error, the shape `tasks::until_error` takes), `pub fn counters(&self) -> LossCounters`.
  - `pub struct StoreLink { pub live: Receiver<'static, CriticalSectionRawMutex, Ready, 16>, pub acks: Sender<'static, CriticalSectionRawMutex, ReadingId, 8>, pub requests: Sender<'static, CriticalSectionRawMutex, BacklogRequest, 1>, pub replies: Receiver<'static, CriticalSectionRawMutex, Option<Ready>, 1> }`, with `pub struct BacklogRequest { pub skip: Vec<ReadingId>, pub drain_ended: bool }`.
  - `#[derive(Debug, thiserror::Error)] pub enum StoreError { Mount(#[source] EspError), Write(#[source] JournalError<std::io::Error>), Thread(#[source] std::io::Error), BootId(#[source] EspError) }`; `StdFiles::Error` is `std::io::Error`. with `HasFault` mapping to `E-58`, `E-59`, `E-5A`, `E-5B`.
  - `struct StdFiles` implementing `JournalFiles` over `std::fs` under `/store`, `append_lines` ending in `File::sync_all`, `usage` from `MountedLittlefs::info`.

- [ ] **Step 1: Write `start`**: `Littlefs` and `MountedLittlefs` are not `Send` (raw pointers in `PartitionRawData`, `fs/littlefs.rs:30-35`, `io.rs:192-195`), so everything below runs inside the spawned thread, and the thread sends its setup `Result` back to `start` over a `std::sync::mpsc::sync_channel(0)`; `start` blocks on it. In the thread: mount with `Littlefs::new_partition("readings")` and `MountedLittlefs::mount(&mut littlefs, "/store")`; on error `warn`, `littlefs.format()`, mount again; second error is `StoreError::Mount`. SAFETY comment: the store owns the only handle of the partition. Read and commit `boot + 1` in NVS `fak_store`; read `ResetReason::get()` and map it to `ResetKind` with an exhaustive `match`, no `_` arm (the eight "RTC continued" reasons of spec section 7 give `RtcContinued`; every other variant, `Sdio`, `ExternalPin`, `EfuseError`, `CPULockup`, `Watchdog`, `PowerOn`, `Brownout`, `Unknown` included, gives `RtcMayBeReset`) and log it at `info`; `Journal::open`; add `Opened.dropped_untimed` to the NVS counter and log one `warn` per entry of `untimed_by_boot`; spawn the thread (6144 bytes).
- [ ] **Step 2: Write the thread loop**: one `block_on(select)` over the input channel, `acks`, `requests` and the SNTP signal. Batch: `journal.append`, then `try_send` each returned `Ready` to `live`. SNTP signal: `anchor(anchor_offset(...))` with `raw_at_mount` and `instant_at_mount` read in `start`. After each `append`, persist `take_dropped_full()` into NVS when non-zero. Write errors: retry after 1 s, after 3 in a row raise `failed` with `StoreError::Write` and stop reading the input channel.
- [ ] **Step 3: `StoreHandle::failed`**: waits for the thread's failure and returns it as `Err`. No new function in `tasks`: `main.rs` passes it to the existing `tasks::until_error`, which gives the `TaskExit` the error's own code.
- [ ] **Step 4: Build and docs**: `cargo build`, `cargo test --doc -p fak-esp --all-features`, `RUSTDOCFLAGS="-D warnings" cargo doc -p fak-esp --no-deps` with `--all-features` and `--no-default-features`. Expected: all pass.
- [ ] **Step 5: Gate, review, commit**

### Task 7: Boot without network

**Files:**
- Modify: `fak-core/src/wifi_link.rs`, `fak-esp/src/wifi.rs`, `fak-esp/src/sntp.rs`, `fak-esp/src/network.rs`, `fak-esp/src/boot.rs`, `fak-esp/src/mqtt.rs` (`wait_connected` removal, and `Health` in `on_event`), `fak-esp/src/tasks.rs` (docs), `fak-esp/src/lib.rs` (crate example), `src/main.rs`, `fak-core/src/fault.rs`, `fak-core/src/morse.rs`, `fak-core/src/readout.rs`, `docs/error-codes.md`, `CLAUDE.md`
- Create: `fak-core/src/health.rs`

**Interfaces:**
- Produces:
  - `fak_core::health::Health` (`const fn new()`, atomics, `Sync`) with `set_wifi_up(bool, now: Duration)`, `set_broker_up(bool, now: Duration)`, `set_synced(now: Duration)`, `pub fn code_to_show(&self, now: Duration) -> Option<Fault>`.
  - `WifiLinkMonitor::step` loses `Action::Restart`; `pub fn retry_delay(&self) -> Duration` grows from 5 s to 60 s.
  - `wifi::connect(...) -> Result<EspWifi<'static>, WifiError>` returns after starting the driver and one association attempt.
  - `async fn wifi::monitor(wifi, health: &Health)`, a loop that never returns, with output `()` like `display_loop`; in `main.rs`, `tasks::until_error(wifi::monitor(...))` becomes `tasks::forever(TaskFault::WifiMonitor, wifi::monitor(...))` with a new `TaskFault::WifiMonitor = 0x84` and its row (`E-83` is `TaskFault::Config`). `TaskFault::ALL` and its count in the tests go from 4 to 5.
  - WiFi codes with no gap: `WifiFault::Mac = 0x17` and `WifiFault::LinkLost = 0x18`.
  - `sntp::start(server: &str, on_sync: impl FnMut() + Send + 'static, health: &'static Health) -> Result<EspSntp<'static>, SntpError>` with `EspSntp::new_with_callback`. It replaces `sntp::sync`; `sntp::unix_secs` stays, and its docs and the module docs must link to `start` instead of `sync`.
  - `mqtt::start` takes `health: &'static Health` as its last parameter; `on_event` calls `health.set_broker_up(true, now)` on Connected and `set_broker_up(false, now)` on Disconnected. It goes here so that Task 8 never shows `E-32` with a healthy broker.
  - `network::setup(config, modem, sysloop, nvs, health: &'static Health, on_sync: impl FnMut() + Send + 'static)` no longer waits for SNTP or the broker. `boot::network` already takes the `EspDefaultNvsPartition` as a parameter. The store parameters arrive in Task 9.

- [ ] **Step 1: Failing tests**
  - `health`: `nothing_shown_before_5_minutes`; `wifi_down_shows_18` (`E-18` after 300 s down); `broker_down_with_wifi_up_shows_32`; `no_sync_shows_21`; `order_is_18_32_21` (all down gives `E-18`); `recovery_clears_the_code`.
  - `fault`: `Mac` gives `0x17`, `LinkLost` gives `0x18`, and the count of `WifiFault::ALL` is 9.
  - `wifi_link`: `never_restarts` (down for an hour gives only `Retry`); `retry_delay_caps_at_60_s`.
- [ ] **Step 2: Run** `cargo test-core health`, then `cargo test-core fault`, then `cargo test-core wifi_link`; expected: FAIL.
- [ ] **Step 3: Implement** the fak-core parts.
- [ ] **Step 4: Implement** the fak-esp parts and update the callers in `boot.rs` and `src/main.rs` in the same step, so the gate builds.
  Keep, as codes shown only: `WifiFault::LinkLost` (`E-18` after the renumbering below), `SntpFault::Timeout` (`E-21`), `MqttFault::BrokerTimeout` (`E-32`); their rows say "shown on the display while it lasts, no restart".
  Remove, with their rows: `WifiFault::Associate` (`E-17`), `WifiFault::IpAddress` (`E-18`), `WifiFault::IpInfo` (`E-19`, because `connect` returns before there is an IP address), with their `WifiError` variants, and `WifiError::LinkDown`, `MqttError::ConnectTimeout`, `MqttHandle::wait_connected`, `Shared::connected`, `SntpError::Timeout`.
  `SetupError::Sntp` stays: it carries `SntpError::Start` (`E-20`).
  Renumber the rest, so the WiFi block has no gap: `Mac` from `E-1A` to `E-17`, `LinkLost` from `E-1B` to `E-18`.
  Both numbers had another meaning before, so say so in the commit message: a device shows the old codes until it is flashed.
  Update every place that names one: `git grep -nE 'E-1[7-9AB]|0x1[7-9AB]|WifiFault::(Associate|IpAddress|IpInfo|Mac|LinkLost)' -- CLAUDE.md docs/error-codes.md fak-core fak-esp src`.
  Where `E-1B` is only the example of a hex code (`CLAUDE.md`, `docs/error-codes.md`, `fault.rs`, `morse.rs`, `fak-esp/src/lib.rs`), use `E-5A`, a real code since Task 5.
  In `morse.rs` that changes expected values too, with `Fault::Hardware(HardwareFault::StorageThread)`:
  the module example waits 6,500 ms (65 units: three repetitions of 17 and two gaps of 7), and `element_and_character_gaps` takes 15 steps ("5" is `.....`, "A" is `.-`).
  `every_high_digit_matches_itu` uses `Associate`: use another WiFi variant there.
  Update the examples that stop compiling: `until_error(wifi::monitor(...))` in `fak-esp/src/lib.rs` and `fak-esp/src/tasks.rs`, and `boot::network(...)` in `fak-esp/src/lib.rs` and `fak-esp/src/boot.rs`.
  `CLAUDE.md` and the `until_error` docs name `wifi::monitor` as its example: name the store instead.
  Until Task 10, it passes a no-op `on_sync`.
- [ ] **Step 5: Run** `cargo test-core`, `cargo build` and `cargo test --release --doc -p fak-esp --all-features`; expected: PASS.
- [ ] **Step 6: Gate, review, commit**

### Task 8: Display alternates link codes

**Files:**
- Modify: `fak-esp/src/display.rs`, `fak-esp/src/lib.rs` (crate example), `src/main.rs` (the `display_loop` call)

**Interfaces:**
- Consumes: `Health::code_to_show`.
- Produces: `display_loop<S: Draw>(gauge: &dyn Gauge, screen: &mut S, health: &Health)`.

- [ ] **Step 1: Implement**: when `code_to_show` is `Some`, cycle 4 s of the readout and 2 s of the code (the same drawing `restart::fail` uses for codes); otherwise behave as today.
- [ ] **Step 2: Build**, and compile the examples as in Task 7, Step 5; expected: PASS. Board check in Task 11.
- [ ] **Step 3: Gate, review, commit**

### Task 9: MQTT live, acknowledgements and backlog

**Files:**
- Modify: `fak-esp/src/mqtt.rs`, `fak-esp/src/network.rs`, `fak-esp/src/boot.rs`, `fak-esp/src/lib.rs` (crate example), `src/main.rs` (callers of `mqtt::start` and `publish_loop`), `fak-core/src/journal.rs` (`is_delivered`)

**Interfaces:**
- Consumes: `StoreLink`, `StoreHandle::counters`, `Topics::backlog`, `payload::reading(&Reading, ReadingId)`.
- Produces:
  - `mqtt::start(topics: &Topics, broker: Broker<'_>, actionables: ActionableIds, store: StoreLink, counters: StoreHandle, health: &'static Health) -> Result<MqttHandle, MqttError>`; `send_reading` and `Shared::readings` stay, only for live-only gauges.
  - `fak_core::journal::is_delivered(reason_code: u32) -> bool` (`reason_code < 0x80`); `esp_mqtt5_reason_code_t` is a `c_uint`.
  - `publish_loop` takes two lists, `journaled: &[&dyn Gauge]` and `live_only: &[&dyn Gauge]`. It collects one `Vec<(&'static str, Reading)>` per tick from the first and calls `StoreHandle::append`; the second goes through `send_reading`, as today.
    `moisture-01-mv` is live only: journaling it would halve the capacity, and it only serves to calibrate.

- [ ] **Step 1: Failing test** `delivered_codes`: `is_delivered(0x00)`, `is_delivered(0x10)` true; `is_delivered(0x80)`, `is_delivered(0x87)`, `is_delivered(0x1_00)` false.
- [ ] **Step 2: Run** `cargo test-core`; expected: FAIL. **Step 3:** implement; expected: PASS.
- [ ] **Step 4: Raw PUBLISHED handler**: `esp_mqtt_client_register_event(client.handle(), esp_mqtt_event_id_t_MQTT_EVENT_PUBLISHED, Some(on_published), shared_ptr)`; `unsafe extern "C" fn on_published(arg: *mut c_void, base: esp_event_base_t, id: i32, event_data: *mut c_void)` reads `msg_id` (`c_int`, converted to `u32` like `MessageId`) and `reason_code` (`c_uint`) from `*(event_data as esp_mqtt_event_handle_t)` and `try_send`s them into a new `Shared::published: Channel<_, (u32, u32), 8>`. SAFETY comments for the leaked pointer and the event cast. The Rust callback ignores `Published`.
- [ ] **Step 5: Thread loop** (`select6` from embassy-futures, which has no `select7`, so nest two: today's four sources, `online`, `subscribe`, live-only readings and the configuration report, and the new ones): add the live channel, `Shared::published`, the backlog reply and a 10 s drain timer to the `select`. Live: drop if `!link_up`, else publish with `reading_props` and record `msg_id -> (ReadingId, sent_at)`. Published: look up, `is_delivered` then `acks.try_send(id)`, else `error` log and stop the drain until the next Connected. Drop map entries older than 120 s. Drain: on Connected and after each backlog ack or timeout, send a `BacklogRequest` with the live IDs of the last 120 s; publish the reply to `topics.backlog(name)` with a new `backlog_props` (`message_expiry_interval: 0`), no retain; `None` ends the drain with `drain_ended: true`. A new drain starts on Connected, when a map entry expires, after a backlog timeout, and every 5 minutes while connected, so readings skipped or expired come back. A full `acks` channel drops the ack with a `warn` (a later duplicate, not a loss). `online` uses `payload::online(ts, store.counters())`, with `ts = 0` while `Health` says the clock never synced this boot (`sntp::unix_secs` gives seconds since boot then, not 0), and is published again on the first sync.
  Update `network::setup`, `boot::network` and `src/main.rs` to pass `StoreLink` and `StoreHandle` in this step; `main.rs` gets them from `boot::store` (Task 6).
- [ ] **Step 6: Fix the properties comments** at the `online_props` and `reading_props` SAFETY blocks: esp-mqtt clears the pointer after each publish it could build (`mqtt_client.c:2513-2515`), so it is set before every publish.
- [ ] **Step 7: Build and doc checks** as in Task 6, Step 4.
- [ ] **Step 8: Gate, review, commit**

### Task 10: Wire it in `main.rs`

**Files:**
- Modify: `src/main.rs`, `fak-esp/src/boot.rs`

- [ ] **Step 1**: check the order in `main()`: `boot::store` right after `boot::screen` and before `boot::network`; the SNTP `on_sync` passed to `boot::network` calls `store.sntp_synced()`.
- [ ] **Step 2**: add `tasks::until_error(store.failed())` to the task array.
- [ ] **Step 3: Gate, review, commit**

### Task 11: Board tests

- [ ] **Step 1: Broker ACL**: read `fak-supporting/config/` (on the machine that has it) and confirm the device user may publish to `fak/v1/devices/<id>/readings/#`; fix the ACL there if it allows only `readings/+`.
- [ ] **Step 2**: run board tests 1 to 7 of spec section 12, in order, and record each result in this plan.
- [ ] **Step 3**: add the bullets this work earned to "Traps and practices" in `CLAUDE.md`, and the `partitions.csv` and `--erase-parts otadata` facts to the Hardware section. Commit.

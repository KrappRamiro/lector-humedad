# Store-and-forward of readings to flash (issue #17)

Status: design, 2026-12-22, revised after an independent review the same day.
Issue: #17, "Store-and-forward readings to flash while the MQTT broker is down".

## 1. Goal and decisions already taken

Today a reading that can't reach the broker is lost.
The goal is that every reading the sensor takes reaches the broker exactly once from the consumer's point of view, with the right `ts`, even across a broker outage, a WiFi outage, an internet outage and a reboot in the middle of any of them.

Decisions the user took (2026-11-30 in the issue, 2026-12-22 in the design session):

1. Readings go to internal flash, not to an SD card.
2. Saving to flash does not depend on the MQTT thread, and works with no broker and across a reboot.
3. The file system is LittleFS (section 3 has the reasons).
4. WiFi, SNTP and the broker all stop being required at boot.
   The device boots, measures and stores with none of them, and catches up when they come back.
5. Readings taken without wall-clock time are fixed when SNTP syncs (section 7).
   Readings that can never be placed in time are deleted from flash with a `warn` log.
   Doing something better with them is a possible future improvement; the stored format keeps what that would need.
6. OTA comes later, so the partition table made now leaves room for two app slots.
7. The live reading keeps working as today: QoS 1, `retain = true`, message expiry 180 s, on `readings/{name}`.

Accepted losses, each one counted and reported (section 6, "Counters"):

- readings that can't be placed in time (decision 5);
- the oldest readings when the journal is full (section 6);
- on a power cut, the batches still in the store's input channel (at most 4 ticks) and the batch being written.

## 2. How it works today

- `publish_loop` queues one reading per gauge every 60 s with `MqttHandle::send_reading` (`fak-esp/src/mqtt.rs`).
  The queue is `Shared::readings`, an embassy `Channel` of 8, and `send_reading` drops the new reading when it is full.
- The MQTT thread is the only consumer of that channel (`mqtt_thread`).
  It sets `message_expiry_interval: 180` (`reading_props`) and publishes with QoS 1 and retain.
- The payload is `{ "value": 42, "ts": 1700000000 }`, `ts` in Unix seconds (`fak-core/src/payload.rs`, `reading`).
  The moisture sensor takes `ts` from `sntp::unix_secs()` when it samples (`fak-esp/src/moisture.rs`).
- `network::setup` blocks on WiFi, then on SNTP (30 s), then on the broker (30 s), and every failure restarts the device (`fak-esp/src/network.rs`, `boot::network`).
  So with the broker down, a reboot enters a restart loop that takes no readings at all.
- `wifi::monitor` returns `LinkDown` (`E-1B`) after the link stays down for `DOWN_LIMIT`, which restarts the device (`fak-esp/src/wifi.rs`).
- esp-mqtt 1.1.0 (the locked `espressif/mqtt` component) accepts a QoS 1 publish while disconnected: it stores it in the RAM outbox and returns a message ID (`mqtt_client.c:2622-2632`).
  The outbox deletes a message 30 s after it was stored (`OUTBOX_EXPIRED_TIMEOUT_MS`, default `30*1000`, `mqtt_config.h:105-108`, `mqtt_client.c:1922-1938`).
  So today a reading taken during an outage longer than 30 s is lost even before a reboot.
- esp-mqtt raises `MQTT_EVENT_PUBLISHED` for every PUBACK, whatever its MQTT 5 reason code (`mqtt_client.c:1730-1745`).
  The code is in `esp_mqtt_event_t::reason_code` (`include/mqtt_client.h:235`), and esp-idf-svc 0.54.2 exposes only `EventPayload::Published(msg_id)` (`mqtt/client.rs:1242`), with no way to read the raw event.
- Message IDs are random, because `CONFIG_MQTT_MSG_ID_INCREMENTAL` is not set (built `sdkconfig`).
- espflash 4.7.0 flashes its own default partition table, because the project passes none.
  For the ESP32-C3 the factory app partition starts at `0x10000` and takes the rest of the flash (`default_partition_table` in `espflash/src/image_format/idf.rs`, tag v4.7.0).
- The release app image is 1,322,896 bytes (`espflash save-image` on the release ELF, 2026-12-22).

## 3. Approaches

### File system

| | FAT + wear levelling | LittleFS | Own log on a raw partition | NVS |
|---|---|---|---|---|
| Survives a power cut | No (`file-system-considerations.rst`, table row "Power failure protection"; `:98`, "low resilience against sudden power-off events") | Yes (same table; littlefs README, "Power-loss resilience") | Only as well as we write it | Yes, but "not suitable for logging" (`file-system-considerations.rst`, NVS section) |
| Comes with ESP-IDF v6.1 | Yes | No: `joltwallet/littlefs` from the registry | Yes (`esp_partition`) | Yes |
| Rust API | `std::fs` | `std::fs` (VFS), `esp_idf_svc::fs::littlefs` + `io::MountedLittlefs` | `esp_idf_svc::partition::EspPartition` read/write/erase | `EspNvs` |
| Host tests of the storage | No | No | Yes | No |

**Chosen: LittleFS.**
FAT is out because it doesn't survive a power cut, and the device runs unattended on mains power.
NVS is out because ESP-IDF itself says it is not for logs.
Between LittleFS and an own log, the user chose LittleFS: the power-cut logic is the delicate part, and LittleFS brings it already tested by many users, with `std::fs` and room for other files later.
The cost: one more remote component, less predictable erase timing, and no host tests for the storage layer itself.
The design keeps the parts we write (record format, cursor, time fixing) pure and in `fak-core`, so they still get host tests.

### Where the backlog goes

| | Same topic, `retain = false`, no expiry | Separate topic `readings/{name}/backlog`, `retain = false`, no expiry (chosen) |
|---|---|---|
| Retained value | Untouched: a publish with retain 0 is never stored as retained and never replaces it (MQTT 5.0, 3.3.1.3) | Untouched, same reason |
| Live consumers (a dashboard on `readings/+`) | See old values arrive mixed with live ones | See nothing new: `+` matches one level only |
| History consumers | One subscription | Subscribe to `readings/#`, which matches both |

**Chosen: the separate topic.**
A consumer of `readings/{name}` keeps the meaning it has today, "the latest value", and only a consumer that wants history opts into the backlog.
Both topics carry the same reading ID (section 6), so a consumer that subscribes to both drops the copy.

Not chosen: the same topic with retain and the 180 s expiry.
It would leave an old reading as the retained value, and most backlog messages would expire before anyone read them.

## 4. Data flow

```
sensor task ──► LatestGauge ──► publish_loop (every 60 s)
                                   │ store::StoreHandle::append (never blocks)
                                   ▼
                         ┌──────── store thread ────────┐
                         │ owns the LittleFS journal     │
                         │ appends + fsync each reading  │
                         │ anchors ts on the SNTP sync   │
                         └──┬──────────────▲──────────┬─┘
                  live (final ts only)     │ acks      │ backlog, one at a time
                            ▼              │           ▼
                         ┌──────────── MQTT thread ───────────┐
                         │ live: readings/{name}, retain, 180 s│
                         │ backlog: readings/{name}/backlog    │
                         │ PUBACK (raw handler) → ack          │
                         └─────────────────────────────────────┘
```

- `publish_loop` no longer talks to the MQTT handle for readings.
  On each tick it collects the latest reading of every gauge into one batch and calls `StoreHandle::append`, which `try_send`s the batch into the store's input channel (capacity 4 batches).
  One message per tick, whatever the number of gauges, so adding sensors never fills the channel.
  At one batch a minute the store thread empties it long before it fills; if it ever is full, the batch is dropped with a `warn` log, like today.
- The store thread is the only owner of the journal files.
  It writes every reading of a batch and calls `File::sync_all` once per batch before it forwards them, so a reading that left the store is already on flash.
  The LittleFS VFS implements `fsync` (`esp_littlefs.c:449`); a `flush` alone writes nothing.
- It is a thread of its own because `std::fs` calls block, and on the main executor a slow write would freeze the display and the sensor task.
  A 4 KB sector erase takes 70 ms typical and 500 ms at most (ESP32-C3-MINI-1 datasheet v2.3, §6.5, Table 6-8, p. 23).
  During an erase the single-core C3 disables the flash cache, which stalls every task that runs from flash, the store thread's included; a thread doesn't avoid that pause, it only keeps the main executor from also waiting for the rest of the write.
- The MQTT thread never touches the flash, and the store never touches the MQTT client.
  They talk only through channels, with `try_send` in both directions, so neither can block the other.
- `store` is not behind a Cargo feature: `mqtt` is always compiled (`fak-esp/src/lib.rs:106`) and depends on it.

## 5. Flash layout

### Partition table

New `partitions.csv` at the root, for a 4 MB flash.
It follows the OTA layout of ESP-IDF's own example (`docs/en/api-guides/partition-tables.rst:42-49`) for the first three rows:

```
# Name,    Type, SubType,  Offset,   Size
nvs,       data, nvs,      0x9000,   0x4000
otadata,   data, ota,      0xd000,   0x2000
phy_init,  data, phy,      0xf000,   0x1000
ota_0,     app,  ota_0,    0x10000,  0x1C0000
ota_1,     app,  ota_1,    0x1D0000, 0x1C0000
readings,  data, littlefs, 0x390000, 0x70000
```

- `nvs` shrinks from espflash's 24 KB to 16 KB, so it no longer overlaps `otadata`.
  Its old pages may no longer be valid: `EspDefaultNvsPartition::take` erases and reinitializes NVS on `NO_FREE_PAGES` or `NEW_VERSION_FOUND` (`esp-idf-svc-0.54.2/src/nvs.rs:91-98`), and the WiFi credentials come from `cfg.toml`, so only the saved calibration of each sensor can be lost.
  After that flash, check that `defaults` in `config/reported` is empty; a retained `config/desired` restores it alone.
- `ota_0` and `ota_1` are 1.75 MB each and start on 64 KB boundaries.
  The app is 1.32 MB today, which leaves 28 % of the slot free.
  Until OTA exists the bootloader boots `ota_0`, and `ota_1` stays empty.
- `readings` is 448 KB (112 blocks of 4 KB) and ends at `0x400000`.
- `littlefs` is a valid data subtype (`0x83`, `gen_esp32part.py:89`).
- `sdkconfig.defaults` gets only `CONFIG_ESPTOOLPY_FLASHSIZE_4MB=y` (the built `sdkconfig` says 2 MB today).
  It does not get `CONFIG_PARTITION_TABLE_CUSTOM*`: the esp-idf-sys README says not to set them and to pass the table to espflash instead (`esp-idf-sys-0.39.0/README.md:90-93`).
- The runner in `.cargo/config.toml` becomes `espflash flash --monitor --partition-table partitions.csv`.
- Before the first flash with the new table, `espflash board-info` confirms the flash is 4 MB.
  The ESP32-C3 Super Mini usually carries 4 MB, but this board hasn't been checked.
- The first flash with the new table also passes `--erase-parts otadata`, because `0xd000` to `0xf000` holds old NVS pages that the bootloader would read as invalid OTA data.
  The plan checks on the board that the device then boots `ota_0`.

### Component and mount

- `fak-esp/Cargo.toml`, next to the `espressif/mqtt` entry (one manifest only, per the trap in `CLAUDE.md`): `[[package.metadata.esp-idf-sys.extra_components]] remote_component = { name = "joltwallet/littlefs", version = "1.23" }`.
  Version 1.23.4 is the newest (2026-12-01) and declares `idf: ">=5.0"`; the esp-idf-svc 0.54.2 docs show `1.14` as an example.
  After the edit, `touch sdkconfig.defaults` and rebuild debug and release (trap in `CLAUDE.md`).
- Mount at `/store` with `Littlefs::new_partition("readings")` and `MountedLittlefs::mount`.
  `mount` passes a default `esp_vfs_littlefs_conf_t`, so `format_if_mount_failed` is off (`esp-idf-svc` `io.rs:214-236`).
  The store therefore mounts, and if that fails it logs a `warn`, calls `Littlefs::format`, and mounts again.
  A fresh partition takes this path on the first boot.
  A second failure is `E-58`.
- `MountedLittlefs::mount` takes its `T` by value and drops it on error.
  The store passes `&mut Littlefs` as `T` (it accepts any `BorrowMut<Littlefs<_>>`), so the `Littlefs` survives a failed mount for `format`, and stays alive in the store thread.
- `new_partition` is `unsafe`: the partition must not be used elsewhere while mounted.
  The store owns the only handle, which is the SAFETY argument.

### Wear budget

- Endurance: at least 100,000 program/erase cycles and 20 years of retention (ESP32-C3-MINI-1 datasheet v2.3, §6.5, Table 6-8, p. 23).
  That module carries the same chip family; the Super Mini's flash part is not documented, so this is the reference figure, not a guarantee.
- Load: one batch per minute is 1440 syncs a day, however many gauges the device has, because the store syncs once per batch.
- Worst case assumed: each sync costs at most 2 block erases (one data block, one metadata compaction), so 2880 erases a day.
  More gauges make each batch longer, not more frequent; a batch of a few hundred bytes stays inside one block, so the assumption holds up to about 50 gauges.
  LittleFS levels wear dynamically (README, "Dynamic wear leveling") over the 112 blocks: about 26 erases per block per day, so 100,000 cycles last about 10 years.
- The cursor (section 6) is rewritten at most once every 32 acknowledgements, and a file that small lives inside LittleFS metadata, so it adds about 3 % to that.
- The plan includes a soak check that logs `MountedLittlefs::info` (which wraps `esp_littlefs_info`) every hour for a day, to replace the assumption with a number.

## 6. The journal (pure logic in `fak-core::journal`)

### Reading ID

- `boot`: a `u32` boot counter in NVS (namespace `fak_store`, key `boot`), read, incremented and committed before the first reading.
  NVS survives a reformat of `readings`, so IDs don't repeat when the journal is lost.
  It resets once, when the new partition table shrinks NVS; no consumer depends on IDs before this change.
- `seq`: a `u32` that starts at 0 on every boot and counts appended readings.
- `(boot, seq)` is unique per device.

### Payload

Live and backlog carry the same body:

```json
{ "value": 42, "ts": 1700000000, "boot": 17, "seq": 305 }
```

`payload::reading` takes the ID and the final `ts`.
The doctest and host tests in `payload.rs` change with it, and its docs say that consumers drop duplicates by `(boot, seq)`.

### Files

- Segment files `/store/seg-NNNNNNNN.log`, numbered from a counter, 256 records each.
  The store opens the newest one in append mode, and starts a new one when it holds 256 records.
- One text line per entry, so a dump of the partition can be read by eye:
  - `R <boot> <seq> <final> <raw_ts> <name> <value>`: a reading.
    `<final>` is `1` when `raw_ts` is already the final `ts` (section 7) and `0` when it is provisional.
    `<raw_ts>` is the `ts` the sensor gave, in seconds.
    `<value>` is `i42` or `b1`, one letter per `Value` variant, matched without a `_` arm so a new variant fails to compile in the parser.
  - `A <boot> <offset>`: the anchor of `boot`, written once when that boot's clock syncs: `ts = raw_ts + offset` for every provisional reading of `boot`.
  - `C <boot> <prev_boot>`: `boot` started with a Core Reset, so `prev_boot`'s clock continued into it (section 7).
- `/store/cursor` holds the position, in journal order, before which every reading is acknowledged.
- A line that fails to parse (a write cut by a power loss before its sync) is skipped with a `warn`.
  LittleFS rolls back to the last sync, so this should only happen to the last line of a segment.

### Cursor and acknowledgements

- Order is journal order: segment number, then line number. `(boot, seq)` is only the ID, never used to decide what is "next".
- The store keeps, in RAM, the set of readings acknowledged after the cursor.
  When the oldest unacknowledged reading gets its ack, the cursor moves past every following reading that is already acknowledged.
- The cursor file is rewritten when the cursor has moved 32 times since the last write, and when a backlog drain that sent at least one reading ends.
  In steady state, with no backlog, that is once every 32 live readings.
  After a reboot, the readings between the stored cursor and the real one are sent again; the consumer drops them by ID.
- A segment whose last reading is before the cursor is deleted.
- When the journal uses more than 75 % of the partition, the oldest segment is deleted with a `warn` that names how many unsent readings it held.
  LittleFS needs free blocks to work, and losing the oldest readings is better than refusing new ones.
  At about 45 bytes per line, 75 % of 448 KB is about 7,500 readings.
  That is 5 days of outage with one gauge at one reading per minute, and 1.3 days with four.
  Capacity divides by the number of gauges; "Several gauges" below has the options if a device needs more.
- The backlog reader keeps its file and line position between requests, so a drain reads each segment once.

### Several gauges

A device can have several gauges, of the same kind (two moisture sensors) or of different kinds (a temperature sensor beside a moisture one).
The design covers that as follows:

- Every `R` line carries the gauge name, and the backlog publishes to that gauge's topic.
- `seq` counts every reading of the boot, across all gauges, so `(boot, seq)` stays unique per device and the consumer needs no gauge name to drop a duplicate.
- A new quantity is a new `Value` variant (rule in `CLAUDE.md`); the line format gives it a new letter, and the parser's `match` without a `_` arm fails to compile until it does.
  A variant that is not an integer or a bool (for example a float temperature) needs its own text form; that is decided when the variant is added.
- One batch per tick keeps the input channel and the sync rate independent of the number of gauges (section 4, and the wear budget in section 5).
- What does grow with the gauges is the journal: capacity in days divides by their number.
  If a device needs more, there are two ways, both outside this issue: a compact binary line (about 16 bytes instead of 45, three times the capacity), or a bigger `readings` partition with smaller OTA slots.
- A future device is another binary of this workspace (rule in `CLAUDE.md`); it uses the same `partitions.csv` through the shared runner in `.cargo/config.toml`.

### Counters

- NVS keys `dropped_full` and `dropped_untimed` (namespace `fak_store`) count the readings deleted for each reason, for the life of the device.
  They are written only when readings are deleted, which is rare.
- The `online` payload carries them: `{ "state": "online", "ts": 1700000000, "dropped_full": 0, "dropped_untimed": 0 }`.
  So a person sees a loss on the broker without USB (rule in `CLAUDE.md`), in the retained availability message.

## 7. Time without SNTP

### What survives a reset

- The project uses `CONFIG_LIBC_TIME_SYSCALL_USE_RTC_HRT=y` (built `sdkconfig`).
  With it, ESP-IDF keeps the boot time in two `RTC_STORE` registers (`esp_libc/src/port/esp_time_impl.c:68-89`), and rebuilds the clock from the RTC counter at every boot: `s_microseconds_offset = esp_rtc_get_time_us() - esp_system_get_time()` (`esp_time_impl.c:92-98`).
  `system_time.rst:11` says the RTC timer persists "across any resets (with the exception of power-on resets)".
- The TRM is stricter than that sentence (ESP32-C3 TRM v1.4, §6.1.3, p. 191, and Table 6.1-1).
  A Core Reset "resets the whole digital system except RTC".
  It covers the software reset that `esp_restart` uses (`restart::fail`, panics), the MWDT watchdogs, the USB-Serial-JTAG resets and the power-glitch reset.
  A System Reset "resets the whole digital system, including RTC".
  It covers brown-out (when configured as System Reset), the RTC watchdog, the super watchdog and the clock-glitch reset.
  A Chip Reset (power-on, or brown-out configured that way) resets everything.
- While running, `SystemTime` advances with the high-resolution timer, under ±10 ppm (`system_time.rst:13`).
  The RTC counter runs from the internal RC oscillator (`CONFIG_RTC_CLK_SRC_INT_RC=y`), whose "frequency stability … is affected by temperature" (`system_time.rst:33`).
  So after a Core Reset the rebuilt clock is off by the RC error over the previous boot's uptime, and can even land earlier than the last reading.
  A clock that survived a reset is close, not exact.

### The rule: every boot anchors its own readings

- At mount, the store reads `ResetReason::get()` (esp-idf-hal 0.48.0 `reset.rs`), `SystemTime::now()` as `raw_at_mount`, and `Instant::now()` as `instant_at_mount`, and logs the reset reason.
- Until **this boot's** SNTP sync, every reading is provisional, even when the clock survived the reset and looks valid.
  This covers the RC drift above: the anchor corrects it.
- `sntp::start` passes a callback (`EspSntp::new_with_callback`) that raises a signal for the store.
  SNTP resyncs every hour (`CONFIG_LWIP_SNTP_UPDATE_DELAY=3600000`), so only the first signal of a boot writes an anchor.
  On that signal, the store computes `offset = now_wall - (raw_at_mount + (Instant::now() - instant_at_mount))`, in seconds, writes `A <boot> <offset>` and syncs it.
  `raw_at_mount + elapsed` is what the pre-sync clock would read now, so `offset` is exactly the jump the sync made.
- A reading is final (`<final> = 1`) when it is appended after the anchor and its `raw_ts >= MIN_VALID_TS`.
  `fak_core::journal::MIN_VALID_TS = 1_796_083_200` (2026-12-01T00:00:00Z).
  The second condition catches a reading sampled before the sync and appended after it, which still carries the pre-sync clock; it is fixed with the anchor like the others.
  A reading sampled less than 100 ms before a sync that moved the clock only by the RC error is taken as final; its error is that small jump.
- At mount, if the reset reason says the RTC continued, the store writes `C <boot> <prev_boot>`.
  Those reasons are `Software`, `Panic`, `TaskWatchdog`, `InterruptWatchdog`, `DeepSleep`, `USBPeripheral`, `JTAG` and `PowerGlitch` (Core or CPU Resets in TRM Table 6.1-1).
  Every other reason, `Watchdog` included (it maps both a core and a system RTC watchdog reset), means the RTC may have been reset.
- Fixing a provisional reading of boot `b`:
  - if `A b` exists, `ts = raw_ts + offset(b)`, exact;
  - else if `C b+next` exists for the boot that followed `b`, `b` takes the offset of that boot, recursively along the chain.
    The error is the RC drift over the uptime between the reading and the end of `b`, the same error the surviving clock had;
  - else the chain is broken by an RTC reset with no sync before it, and the reading can't be placed.
    It is acknowledged (it leaves the backlog), counted in `dropped_untimed`, and logged with one `warn` per boot.
- A reading is ready for the backlog when it is final or fixable.
  A provisional reading of the current boot waits; a reading whose chain is broken is dropped when the store first sees that (at mount, for older boots).

### Live readings before the sync

A live publish carries only final readings.
A provisional reading stays in the journal and goes out as backlog once its anchor exists.
While that happens the retained value is not refreshed, and the 180 s expiry removes it at the broker.
With internet up, SNTP syncs a few seconds after WiFi, so this only delays the first readings of a boot.

## 8. The store thread (`fak-esp::store`)

```rust
pub fn start(nvs: EspDefaultNvsPartition) -> Result<(StoreHandle, StoreLink), StoreError>;

impl StoreHandle {
    pub fn append(&self, batch: Vec<(&'static str, Reading)>);   // one tick, try_send, never blocks
    pub fn sntp_synced(&self);                                   // raised from the SNTP callback
    pub fn failed(&self) -> impl Future<Output = Result<Infallible, StoreError>>;   // for tasks::until_error
}
// StoreLink: the channels between the store and the MQTT thread, given to `mqtt::start`.
```

- `start` mounts (section 5), reads and bumps the boot counter, reads the reset reason, writes the `C` line if it applies, works out which older readings are fixable or dropped (section 7), and spawns the thread with a 6144-byte stack, like the MQTT thread.
  `main.rs` calls it right after the display is up and before the network, so readings are stored even when the network never comes.
- The thread loops on one `block_on(select)` like the MQTT thread does: the input channel, the acknowledgement channel, the backlog request channel, and the SNTP signal.
- After each batch is synced, it `try_send`s each final reading of it to the MQTT thread's live channel (capacity 16, so a tick of up to 16 gauges goes out live).
  A full channel is not a loss: the reading is on flash and goes out as backlog.
- A failed write or sync is retried after 1 s.
  After 3 failures in a row, the thread raises `failed` with `StoreError::Write` and stops accepting readings.
  `main.rs` runs `tasks::until_error(store.failed())`, which returns a `TaskExit` with the error's own fault, so `restart::fail` shows `E-59`.
  (`tasks::forever` can't: it always gives a `TaskFault`, `E-8x`.)
- The thread's `JoinHandle` is dropped, like the MQTT thread's today, and carries the same supervision TODO.

## 9. MQTT changes

- `MqttHandle::send_reading` and `Shared::readings` go away.
  `mqtt::start` takes the `StoreLink` instead.
- `sdkconfig.defaults` gets `CONFIG_MQTT_MSG_ID_INCREMENTAL=y`, so a message ID is reused only after 65,535 publishes and a stale map entry can't match another publish's acknowledgement.
- **Live**: on each reading from the live channel, if `link_up` is false the thread drops it (it is on flash).
  Otherwise it publishes as today (QoS 1, retain, 180 s expiry) and records `msg_id → (reading, sent_at)` in a map it owns.
  Not publishing while disconnected keeps esp-mqtt from filling its outbox with messages it deletes after 30 s anyway.
- **Acknowledgements**: esp-idf-svc can't show the PUBACK reason code, so `mqtt::start` registers a second, raw handler with `esp_mqtt_client_register_event(client.handle(), MQTT_EVENT_PUBLISHED, …)`.
  The handler is an `extern "C" fn` that reads `msg_id` and `reason_code` from the `esp_mqtt_event_t` and `try_send`s both to the MQTT thread; it never blocks.
  The thread maps the ID to the reading and sends it to the store as acknowledged only when `reason_code < 0x80`.
  `0x10` (no matching subscribers) is a success: the broker accepted the message.
  A code of `0x80` or above, such as `0x87` (not authorized), is logged as an `error` with the topic, and the reading stays in the journal.
  The `Rust` callback ignores `EventPayload::Published`.
- Map entries older than 120 s are dropped, so a message esp-mqtt deleted from its outbox comes back as backlog.
- **Backlog**: on every Connected, and after each backlog acknowledgement or timeout, the thread asks the store for the next reading that is ready (section 7) and not acknowledged.
  The MQTT thread passes the IDs it sent live less than 120 s ago with each request, and the store skips those.
  It publishes the reading to `topics.backlog(name)` with QoS 1, no retain and no expiry, and waits for its acknowledgement or 10 s before asking for the next.
  One message in flight keeps the drain simple and slow, as the issue asks: 7,500 readings at a LAN round trip of tens of milliseconds still drain in minutes.
  The drain stops on Disconnected and starts again on the next Connected.
  A refused backlog publish (code `0x80` or above) stops the drain until the next Connected, so a broker ACL error doesn't spin.
- Properties: the backlog publish sets its own `esp_mqtt5_publish_property_config_t` with `message_expiry_interval: 0` before each publish.
  esp-mqtt clears the property pointer after each publish it could build (`mqtt_client.c:2513-2515`), and keeps it only when building failed, so setting it before every publish is still required.
  A zero expiry omits the property (`mqtt5_msg.c:1096`).
  The SAFETY comment of `online_props` in `mqtt_thread`, which says the pointer "stays in the client until replaced", is fixed in the same change.
- `fak_core::topics::Topics::backlog(name)` builds `fak/v1/devices/{device_id}/readings/{name}/backlog`.
- The broker ACL in `fak-supporting` must allow the device to publish to `readings/#`, not only `readings/+`.
  `fak-supporting` is not on this machine; the plan checks its `config/` before the board test.

## 10. Boot without network

- `wifi::connect` starts the driver, reads the MAC (needed for the device ID), starts one association attempt and returns without waiting.
  `Associate`, `IpAddress` and `IpInfo` (`E-17` to `E-19` today) are no longer produced.
- `wifi::monitor` never returns `LinkDown`; if its task ever ends, that is a bug with its own code, `TaskFault::WifiMonitor` (`E-84`).
  It keeps reconnecting with a back-off from 5 s up to 60 s, and `WifiLinkMonitor` loses its `Restart` action.
- `sntp::start` starts the client with the sync callback (section 7) and returns at once.
- `mqtt::start` starts the client and returns; nothing calls `wait_connected` during boot.
- `online` can go out before the first sync of a boot; until then its `ts` is `0`, and the MQTT thread publishes `online` again right after the first sync.
  esp-mqtt reconnects on its own.
- The device must still tell a person, without USB, that a link is down (rule in `CLAUDE.md`).
  A new `fak_core::health::Health` (atomics, shared by the WiFi task, the SNTP callback and the MQTT callback) records since when each link has been down.
  `display_loop` shows the reading for 4 s and the code for 2 s while a link has been down for more than 5 minutes:
  - WiFi not associated or no IP: `E-18` (`E-1B` today, see below).
  - WiFi up, broker not connected: `E-32`.
  - No SNTP sync this boot: `E-21`.
  Only the first one that applies is shown, in that order.
  These codes stop meaning "restart" and mean "shown while it lasts"; their rows in `docs/error-codes.md` say so.
  The variants that are no longer produced (`Associate`, `IpAddress`, `IpInfo`) are removed with their rows.
  The codes after them move down, so the WiFi block has no gap (the user's decision, 2026-12-28): `Mac` becomes `E-17` and `LinkLost` becomes `E-18`.
  The cost is that `E-17` and `E-18` change meaning between firmware versions.
  `E-20` stays, because `sntp::start` can still fail.

## 11. Error codes

New `HardwareFault` variants in the free part of the hardware block (`E-58` to `E-5F`, after the buzzer's `E-50` to `E-57`):

| Code | Variant | When | What to check |
|---|---|---|---|
| `E-58` | `StorageMount` | The `readings` partition is missing, or mounting fails after a format | The partition table was flashed (`--partition-table`), the flash size is 4 MB |
| `E-59` | `StorageWrite` | A journal write or sync failed 3 times in a row | Flash worn out or failing; the serial log has the `EspError` |
| `E-5A` | `StorageThread` | The store thread couldn't be spawned | Free heap |
| `E-5B` | `StorageBootId` | Reading or committing the boot counter in NVS failed | NVS partition; the serial log has the `EspError` |

Every row also goes into `docs/error-codes.md`; the host test that checks the table fails until it does.
These failures restart the device like every other `E-` code today (`restart::fail`).

## 12. Tests

### Host (`cargo test-core`)

- `journal`: line format round trip for every entry type and `Value` variant; a truncated last line is skipped; the cursor moves only over acknowledged readings in journal order; segments are deleted only when fully acknowledged; the 75 % rule deletes the oldest segment and counts its unsent readings.
- Time: a final reading keeps `raw_ts`; an anchor fixes every provisional reading of its boot and none of another; a `C` chain carries the offset back across several boots; a broken chain drops exactly the readings before the break and counts them; a reading with `raw_ts < MIN_VALID_TS` appended after the anchor is fixed, not final.
- The `ResetReason` mapping is an exhaustive `match` in `fak-esp::store` with no `_` arm, so a new esp-idf-hal variant fails to compile; it has no host test.
- `payload::reading` with `boot` and `seq`, and `payload::online` with the counters.
- `health`: which code is shown for each combination, and the 5-minute threshold.
- `wifi_link`: no `Restart`, back-off capped at 60 s.

The journal logic takes a small trait for the files (`JournalFiles`, defined in the plan, Task 4), so the host tests run it against an in-memory fake, and only `fak-esp::store` touches `std::fs` and NVS.

### On the board

1. `espflash board-info` shows 4 MB.
   Flash with the new table and `--erase-parts otadata`; the log shows the boot from `ota_0`, the format of `readings`, and `boot = 1`.
2. Normal run for 5 minutes: each reading arrives once on `readings/moisture-01` with `boot` and `seq`, and nothing on `backlog`.
3. **Main test**: stop the broker (`docker compose stop mosquitto` in `fak-supporting`) for 30 minutes.
   At minute 15 force a reboot with `espflash reset`; the log at boot shows the reset reason, which must be one of the "RTC continued" reasons of section 7 (the USB-Serial-JTAG reset is a Core Reset, TRM Table 6.1-1, `0x15`).
   Start the broker again and subscribe with `mosquitto_sub -v -t 'fak/v1/devices/<id>/readings/#'`.
   It passes when:
   - every reading of the 30 minutes arrives on `readings/moisture-01/backlog`: two `boot` values, `seq` with no gap inside each boot;
   - each `ts` is within 60 s of the time the reading was taken (compare with the serial log);
   - no `(boot, seq)` arrives twice on the backlog topic;
   - after the drain, `mosquitto_sub -C 1 -t 'fak/v1/devices/<id>/readings/moisture-01'` returns the newest live reading, not a backlog one;
   - the `online` message shows `dropped_full: 0, dropped_untimed: 0`.
4. **Clock lost**: unplug the board with the WiFi off (router, or the `cfg.toml` SSID with a prefix character), power it for 10 minutes, then bring WiFi back.
   After 5 minutes the display alternates `E-18`; after the sync the backlog arrives with `ts` fixed, within 60 s of reality.
5. **Two power cuts with no sync**: same as 4, with a second unplug before WiFi is back.
   The serial log shows one `warn` with the count, `online` shows `dropped_untimed` equal to it, and only the second power period arrives.
6. `E-58`: flash once without `--partition-table`; the display shows `E-58`.
7. Soak: one day of normal run, logging `MountedLittlefs::info` every hour (section 5, wear budget).

## 13. Out of scope

- Placing readings whose clock chain is broken (decision 5).
- OTA itself; only its partitions are reserved.
- Supervising the MQTT and store threads.
- More than one message in flight during the drain.
- Running without flash when storage fails; storage failures restart, like every other fault.
- Changing the consumers in `fak-supporting`; they need to drop duplicates by `(boot, seq)`, which `payload.rs` documents.

## 14. Left to the builder

- The exact types inside `StoreLink` (channel capacities other than those given, the request and reply shapes).
- Whether `Health` lives in `fak-core` with atomics or in `fak-esp`.
- The back-off steps of `wifi::monitor` between 5 s and 60 s.
- How the raw PUBLISHED handler gets its channel (a `'static` pointer passed as the handler argument, like `Shared` is leaked today).

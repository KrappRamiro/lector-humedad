# FAK integration: one MQTT contract, runtime calibration, and docs for Claude

Design and task list. Closes issue #23.

## 1. Why

`lector-humedad` started as a test and is now the stable firmware of FAK.
Three things keep it apart from the rest of `~/dev/fak`:

- The firmware receives commands on `commands/{name}`, and the contract in `fak-docs` says `actionables/<id>/command` and `config/desired`. No device uses commands yet, so the change breaks nobody.
- The calibration is a constant, so each sensor unit needs a build and a USB cable.
- Claude has no document that explains how the repos fit together.

## 2. Decisions the user made

1. The contract in `fak-docs` wins: `actionables` for actions, `config/desired` for settings.
2. The runtime calibration (#23) is part of this work.
3. Push straight to `main` in the three repos once the checks pass.
4. The user's uncommitted edits in `fak-docs` go in their own commit.
5. Nothing is in production, so there is no backward compatibility to keep.
6. The folder moves to `~/dev/fak/fak-firmware`, and the GitHub repo is renamed to `fak-firmware`.

Out of scope, each its own project: the broker ACL, a service that stores readings in TimescaleDB, the `result` reply of an actionable, `meta/identity`, `meta/capabilities`, `meta/metrics`.

## 3. Approaches considered for the calibration

- **`config/desired` with the values (chosen).** Retained, so a device that was off gets it when it returns. The sender needs the millivolts, so the device publishes them as one more reading.
- **A "this is dry" / "this is wet" command.** Nobody handles millivolts. But it needs a stored half-finished state, commands expire, and the contract keeps settings out of `actionables`.
- **Keep the constant.** Free, but each sensor swap needs USB.

## 4. Contract

`config/desired`: retained, QoS 1, no message expiry, at most 900 bytes.
Written by a person or a backend.
Each document carries **every** setting the sender wants, because the topic keeps only the last one.

```json
{ "readings": { "moisture-01": { "calibration": { "dry_mv": 2536, "wet_mv": 879 } } } }
```

`config/reported`: retained, QoS 1, no message expiry.
The device writes it at boot, after each `config/desired`, and every 60 s.

```json
{
  "applied": { "readings": { "moisture-01": { "calibration": { "dry_mv": 2536, "wet_mv": 879 } } } },
  "defaults": [],
  "rejected": { "readings": { "moisture-02": "this device has no such reading" } },
  "ts": 1772899200
}
```

- `applied` is the whole configuration in use.
- `defaults` lists the readings with no valid calibration saved, which use the one built into the firmware. A new board, or one that lost its memory, shows up here. A calibration sent over MQTT leaves the list even when it equals the built-in one.
- `rejected` mirrors the last `config/desired` and holds a reason in place of each part the device refused: a reading it doesn't have, a setting it doesn't support, a bad value, a failed save. The other parts are applied.
- `error` appears only when the whole document was refused: not valid JSON, not an object, or too big.
- A reading that `config/desired` doesn't mention keeps its value.
- An empty payload (how MQTT deletes a retained message) keeps the calibration in use and clears `rejected` and `error`. If it arrives before the device read the previous document, that document is withdrawn.
- If a reading or a setting is repeated, the last one counts. At most 8 unknown parts are listed, then a count of the rest. The refusals about the device's own sensors are always listed.
- A `reported` older than 3 minutes means that the device is not answering. The broker drops a document over about 4000 bytes, so the device never sees it and reports no error. The recipe below refuses anything over 900.

`readings/moisture-01-mv`: the averaged sensor voltage in millivolts, published like any reading.

To calibrate: hold the sensor dry, wait for two similar `moisture-01-mv` readings, note the value, repeat in wet soil, then `just device-config <device-id> '<json>'` in `fak-supporting`, which always publishes retained. Calibrate again after swapping a sensor.

## 5. Firmware

**`fak-core` (pure, host tests)**

- `topics`: `command(id)` becomes `fak/v1/devices/{device}/actionables/{id}/command`, and `parse_command` reads it back. New `config_desired()` and `config_reported()`. `CommandNames` becomes `ActionableIds`, so the code uses the word of the contract.
- New module `device_config`, with no hardware, so host tests cover every rule. `CalibrationSlot` holds a gauge name, the calibration in use and whether it was saved. `CalibrationSlots` groups the ones of a device and can't hold a repeated name. `evaluate(payload, slots) -> Result<Evaluation, DocumentError>` returns the changes to make and the refused parts, and `report(slots, outcome, ts) -> String` builds the other document. `evaluate` walks the document with `BTreeMap<String, &RawValue>`, so an unknown part is skipped without recursion and refused alone. Only `{"dry_mv", "wet_mv"}` is a typed struct, with `deny_unknown_fields`; an array in its place is refused, because serde would accept it. New dependencies: `serde` and `serde_json` with `raw_value`.
- `moisture::Calibration::new` also rejects a reading above 3000 mV (the sensor's maximum output) and a span under 100 mV. Both limits catch typing errors such as `23090`. The `dry > wet` check goes first. `to_u32` and `from_u32` pack both values, so a power cut never saves only one.
- `TaskFault::Config`, `E-83`. The plan of issue #17 uses that code for `WifiMonitor`, which moves to `E-84`.

**`fak-esp`**

- `mqtt`: the client always subscribes to `config/desired`, with retain handling 0, so the broker sends the retained copy on every subscribe. Commands keep retain handling 2.
  The connection announces `maximum_packet_size: 4096`. Without it, esp-mqtt announces its 1024-byte buffer (`mqtt5_client.c:689-692`) and the broker drops a bigger message in silence. With it, such a message arrives in chunks, and the first one (the only one with a topic) raises "too big".
  The callback puts a `DesiredMessage` (`Document`, `TooBig` or `Cleared`) in a `Signal`, where the newest wins.
  `MqttHandle::receive_desired()`, and `MqttHandle::report_config(String)`, which also goes through a `Signal`.
- `boot::nvs(screen, buzzer)` takes the partition (`E-03`, as today), and `boot::network` receives it.
- New module `device_config`, with no feature, so a device without a moisture sensor passes no slots and still answers:
  - `SettingsStore`: NVS namespace `fak_cal`, one `u32` per sensor, keyed by gauge name. If the namespace can't be opened, it logs a warning, every sensor uses its default, and every save is refused with that reason. It doesn't stop the device, which can still measure.
  - `config_loop(mqtt, slots, store)`: reports, waits for `config/desired` or 60 s, applies, and starts again. A value is skipped only if it is equal **and** already saved. A new one is saved first and used only if the save worked.
- `MoistureSensor` borrows its `CalibrationSlot`. `run(percent_gauge, millivolts_gauge)` stores both values, and a failed sample clears both. The ADC channel uses the curve-fitting calibration: without it the driver scales every chip the same way and stops at 2500 mV.
- `diagnostics`, off by default, logs the free stack and heap.

Why report every 60 s: esp-mqtt resends an unacknowledged message after 1 s (`mqtt_client.c:2121`), so an old report can land after a new one. The next report repairs that, a failed publish, and a broker that lost its data, with no extra state.

**Load at boot**: a missing entry uses the constant. An entry that can't be read or isn't valid logs a warning and uses the constant. `defaults` shows it.

**`main.rs`**: the constant stays as the default. `CalibrationSlot::new` runs in a `const` block, so a gauge name over 15 characters (the NVS limit) fails the build.

**`fak-supporting`**: `autosave_on_changes true` and `autosave_interval 1`. By default Mosquitto writes its database every 30 minutes, so a power cut brings back an old `config/desired`, and the device would apply it.

## 6. Documents

- `fak-docs/docs/mqtt/organizacion-topicos.md`: the contract above, and a table that marks each topic as implemented or planned. Fix the leftovers listed in section 8, item 11 of the October design (`value` and `v`, `meta/health` and `meta/metrics`, boolean payload, meaning of `ts`).
- `fak-docs/FAK.md`: the map for Claude, in English: what each repo does, the path of a reading, which document decides what, and what doesn't exist yet. `~/dev/fak/CLAUDE.md` is a symlink to it (`FAK.md` gives the command, because `~/dev/fak` is no repo). Claude Code loads it in every subfolder.
- A short `CLAUDE.md` in `fak-docs` and in `fak-supporting`.
- This repo's `CLAUDE.md` loses what the map says (the broker section) and gains the new modules.

## 7. Tasks

1. `fak-docs`: commit the user's edits alone.
2. `fak-core`: topics, `device_config`, `Calibration` limits and packing, fault code. Tests first.
3. `fak-esp`: `mqtt`, `boot`, `network`, `moisture`, `calibration`.
4. `main.rs`, `docs/error-codes.md`, and the spec and plan of #17: `WifiMonitor` is `E-84`; `boot::store` receives the partition; the report and a queue for live-only gauges are two more sources for the MQTT thread's `select6`, so nest it; `moisture-01-mv` goes through that queue and never to the journal, or it halves the capacity; the smaller NVS can erase a calibration, so check `defaults` after that flash.
5. `fak-supporting`: autosave and the `device-config` recipe, which asks for the password of the device's own MQTT user.
6. Gate, code review, board test (section 8).
7. Documents of section 6. Push the three repos.
8. Rename the GitHub repo and update the URL in `Cargo.toml`. Leave the local move as a short script, because the session runs inside the folder: `target/` and `.devenv` hold absolute paths and have to go, and Claude Code keys its local history by folder.

## 8. Board test

With the board on `/dev/ttyACM0` and the local broker:

1. Nothing saved: `reported` shows the constant, with `moisture-01` in `defaults`. Sending the same values takes it out of the list.
2. A valid `config/desired` changes `reported` and the published percentage, with no restart.
3. Restart with the retained message deleted: the value is still in use, from NVS.
4. Retained, and with a restart after each: dry below wet, `23090`, an unknown reading beside a valid one, broken JSON, 200 nested brackets, a 2 KB payload. `reported` says why, and the device doesn't restart on its own.
5. Publish a new `config/desired` while the device is off: it applies it when it returns.
6. Log the free stack of the main task after a parse, with the `diagnostics` feature.

Done on 2027-01-01, all passed. After the worst document, the main task had 5376 of 8192 bytes of stack free and the MQTT thread 4600 of 6144.

## 9. Discarded in review

| Idea | Why not |
|---|---|
| A required, increasing `rev` in `config/desired` | It would catch a stale document, but one huge number typed by mistake blocks every later one. Autosave and a recipe that always retains cover the two cases found. |
| One report in flight, tracked by PUBACK | The periodic report repairs the same race with no state. |
| `E-04` when the settings can't be opened | A restart loop over something the device can work without. |
| `deny_unknown_fields` on the whole document | It refused a valid calibration beside an unknown setting. |
| Leaving NVS for #17 | Today the broker's retained copy would be enough, but the user chose the option with NVS, and #17 needs it to boot offline. |
| A list of sample topics copied from `fak-docs` into a test | The topic tests already hold literal topics. A copy can't notice that the original changed. |

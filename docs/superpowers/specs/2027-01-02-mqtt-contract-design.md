# The rest of the MQTT contract

Status: approved in conversation on 2027-01-02. The user chose the zone in `cfg.toml` and left the rest to the builder.

## 1. Intent

The contract (`../fak-docs/docs/mqtt/organizacion-topicos.md`) describes topics that the firmware doesn't publish yet.
This work implements them, so a future backend can discover a device, watch its health, and command it.

Goals:

- `meta/identity`, `meta/capabilities` and `meta/metrics` on every device.
- `actionables/<id>/result` and `state`, and the reply properties of a command, in the library.
- Proof on the board, for the reader's firmware and for a switch.

Non-goals: storing readings in flash (issue #17), broker access rules, TLS, CPU usage, a dashboard, actionables other than a switch.

Anti-goals:

- `capabilities` that says something the device doesn't do. It must come from the same values that the code uses.
- A command that runs and reports a failure, or a retained `state` that stays wrong.
- A new way to restart the device. None of these topics is worth a restart.

Commands arrive at least once: the device runs a command before esp-mqtt acknowledges it, so a dropped link makes the broker send it again.
That is why a command carries an absolute value (`on`, `off`), never a toggle or a dose.

**Before a real pump:** nothing here limits how long a switch stays on. That limit is a separate design, and it must exist before a pump is connected.

## 2. Approaches for the reply properties

`esp-idf-svc` 0.54.2 doesn't expose the MQTT 5 properties of a received message: `EspMqttEvent` keeps the C event in a private field (`src/mqtt/client.rs:1214`).

| Approach | Trade-off |
|---|---|
| **A second C handler for `MQTT_EVENT_DATA` (chosen)** | Public API only. It needs care in the moment between the start of the client and the registration |
| Transmute `EspMqttEvent` to read its private field | Less code, but it depends on a private layout that an upgrade can change without a build error |
| Put the correlation ID in the JSON payload | No `unsafe`, but it changes the contract and gives up MQTT 5 request/response |

### Exactly one handler takes each command

`new_cb` registers a handler for every event and starts the client before it returns.
A command that the broker kept for the session could arrive before the second handler is registered.

ESP-IDF v6.1 runs the handlers of one event in a fixed order, with the loop mutex held: first the ones for any event of the base, then the ones for that event ID (`esp_event.c`, `esp_event_loop_run`).
Registration takes the same mutex, so it can't happen in the middle of an event.

- The first handler (any event) takes the command when `reply_handler_ready` is false. It has no reply properties, so the command gets no `result`. It writes in `taken` whether it took the command.
- The second handler (data only) takes the command when `taken` is false.
- `start` sets `reply_handler_ready` after the registration succeeds.

The first handler writes `taken` on every data event, chunks and `config/desired` included, so the second never reads an old value.
If the registration fails, commands still work, without a `result`, and a warning is logged.

The second handler reads the properties only of a whole message (`current_data_offset == 0` and `data_len == total_data_len`), and copies them before it returns.
The device accepts packets of 4096 bytes in a buffer of 1024, and the parser of esp-mqtt doesn't check `correlationData` against the buffer (`lib/mqtt5_msg.c:456`), so in a chunked message the pointer can go past it.
Both handlers run on the task of esp-mqtt, so they never block and never call the client.

## 3. Topics

### identity

Retained, QoS 1, no expiry. Sent after each connection.

```json
{ "mac": "a0b7653f1c22", "model": "esp32-c3", "device_type": "lector-humedad", "firmware_version": "0.1.0+1a2b3c4", "zone": "balcon" }
```

- `mac` has the same form as the device ID, so the two can be compared.
- `device_type` and `firmware_version` come from the binary, through `network::Config`. The bench is an example of the root package, so `CARGO_PKG_NAME` would call it `lector-humedad`.
- `firmware_version` is the package version and the short Git commit, because the package version has never changed. Without Git it is the package version alone.
- `zone` is a new key in `cfg.toml`. It is optional, and the field is left out without it, so an existing `cfg.toml` still builds.
- `provisioned_at` leaves the contract: nothing uses it and the device has no source for it.

Rules for `zone` in `fak_core::cfg`: not empty, no line break, at most 64 bytes.

### capabilities

Retained, QoS 1, no expiry. Sent after each connection.

```json
{
  "readings": {
    "moisture-01": { "unit": "%", "min": 0, "max": 100, "interval_s": 60, "expiry_s": 180 },
    "moisture-01-mv": { "unit": "mV", "interval_s": 60, "expiry_s": 180 }
  },
  "actionables": {
    "led": { "type": "switch", "values": ["on", "off"], "safe_value": "off" }
  }
}
```

- `unit`, `min` and `max` come from the gauge, and a field that doesn't apply is left out.
- `interval_s` comes from the `PublishInterval` that `publish_loop` uses.
- `expiry_s` is three intervals, and the same value sets the message expiry of a reading. With the interval of 60 s it is still 180. `PublishInterval` takes whole seconds only.
- `publish_loop` owns the gauges and the interval, so it builds the readings part. The MQTT thread keeps the document and sends it on each connection.
- An actionable that is not in `capabilities` doesn't exist, and a backend ignores its retained `state`.

### metrics

Not retained, QoS 0, no expiry. Sent when the tasks start, and then every 60 s.

```json
{ "uptime_s": 84021, "rssi": -67, "heap_free": 142000, "heap_min_free": 120000, "heap_largest_block": 90000, "reset_reason": "power-on", "ts": 1772899200 }
```

- `rssi` is left out when the driver can't read it.
- `reset_reason` says why the last boot happened. A device without USB has no other way to report a panic or a brownout.
- The first one goes out at once, so a device that restarts every 30 s still says why.
- QoS 0 because a late metric is worthless. esp-mqtt drops it while the device is disconnected.

### command, result and state

`command` keeps its payload, `{ "value": "on" }`.

The device answers on its own `actionables/<id>/result`, QoS 1, not retained, with the `correlationData` of the command:

```json
{ "ok": true }
{ "ok": false, "reason": "invalid_value", "detail": "`value` must be \"on\" or \"off\"" }
```

- A command without `responseTopic` runs and gets no `result`.
- A `responseTopic` other than the device's own `result` topic also runs without a `result`, with a warning in the log. The planned access rules let a device write only there, and a device must not publish wherever a message tells it to.
- `correlationData` of more than 128 bytes counts as no reply requested, with a warning.
- `reason` is one of `invalid_payload`, `invalid_value`, `hardware_error` or `superseded`.
- The device keeps the newest command of each actionable that it hasn't run yet. A newer one replaces it, and the replaced one is answered with `superseded`. A queue that drops the newest could lose the final `off` of a burst.
- No `result` means that the outcome is unknown: the publisher reads `state`. esp-mqtt drops an unacknowledged message after 30 s, and an oversized command gets no answer.

`state` is retained, **QoS 0**, no expiry: `{ "value": "off", "ts": 1772899200 }`.
`ts` is when the last command ran, or when the device put the switch in its safe value. It is not when the message was sent.

QoS 1 would leave it wrong: esp-mqtt sends an unacknowledged message again after 1 s, and after a reconnection, so an old `on` can arrive after a newer `off` and stay retained.
QoS 0 is never sent again, TCP keeps the order, and the device sends the current state of every switch after each connection.

The order is: move the pin, then publish `state`, then publish `result`.

### When a step fails

The MQTT thread keeps one pending flag for each document it owes (`online`, `identity`, `capabilities`, the states).
The states go first, then the subscriptions, `online`, `identity` and `capabilities`. If one fails, the rest wait for it, and the device tries again within 1 s. Nothing sleeps in the thread.

## 4. Code

| Where | What |
|---|---|
| `fak-core/src/gauge.rs` | `GaugeSpec` (name, unit, range), which `LatestGauge::new` takes |
| `fak-core/src/actionable.rs` (new) | `SwitchState`, `Actionable`, `Actionables` (replaces `ActionableIds`), the parser of a command, and the `result` and `state` payloads |
| `fak-core/src/meta.rs` (new) | The `identity`, `capabilities` and `metrics` payloads |
| `fak-core/src/topics.rs` | The new topics |
| `fak-core/src/cfg.rs`, `build.rs`, `cfg.toml.example`, CI | The `zone` rule, and the Git commit |
| `fak-esp/src/mqtt.rs` | The second handler, and the new messages in the thread |
| `fak-esp/src/metrics.rs` (new) | Reads the metrics and sends them, as a task |
| `fak-esp/src/switch.rs` (new) | Drives the switches from the commands, as a task. Each output has its active level, and the level is set before the pin becomes an output |
| `examples/switch_bench.rs` (new) | The bench firmware: one switch on the LED of the board, GPIO8, active low. The gate builds it |
| `../fak-docs` | The contract page, first, in its own pull request |

The command payload is parsed without recursion, like `config/desired`.
Each new task gets a `TaskFault`, and a row in `docs/error-codes.md`.

## 5. Proof

Host tests cover every payload, rule and refusal. The gate passes.

On the board, with the real broker:

1. Each topic has the expected payload, retain flag and properties.
2. A subscriber that connects later gets `identity`, `capabilities` and `state`, and gets no `metrics`.
3. Valid, invalid, oversized and retained commands, with and without reply properties.
4. A command sent while the device is off arrives if it has not expired and the session is under 300 s old, and never otherwise. A burst of commands ends in the last one.
5. The device recovers from a broker restart.
6. `config/desired` still works, and the saved calibration is the same at the end.
7. One hour of use: no restart, and `heap_min_free` stops falling.
8. At the end the board runs the reader's firmware, and the retained topics of the bench are gone.

The buzzer is disconnected tonight, so sound is not checked.

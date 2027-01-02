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
- A command that runs twice, or that runs and reports a failure.
- A new way to restart the device. None of these topics is worth a restart.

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

If the registration fails, commands still work, without a `result`, and a warning is logged.

## 3. Topics

### identity

Retained, QoS 1, no expiry. Sent after each connection.

```json
{ "mac": "a0b7653f1c22", "model": "esp32-c3", "device_type": "lector-humedad", "firmware_version": "0.1.0", "zone": "balcon" }
```

- `mac` has the same form as the device ID, so the two can be compared.
- `firmware_version` and `device_type` are `CARGO_PKG_VERSION` and `CARGO_PKG_NAME` of the binary.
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
- `expiry_s` comes from the constant that sets the message expiry of a reading.

### metrics

Not retained, QoS 0, every 60 s, and no expiry.

```json
{ "uptime_s": 84021, "rssi": -67, "heap_free": 142000, "heap_min_free": 120000, "reset_reason": "power-on", "ts": 1772899200 }
```

- `rssi` is left out when the driver can't read it.
- `reset_reason` says why the last boot happened. A device without USB has no other way to report a panic or a brownout.
- QoS 0 because a late metric is worthless, and esp-mqtt would keep it in memory during an outage.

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
- `reason` is one of `invalid_payload`, `invalid_value` or `hardware_error`.

`state` is retained, QoS 1, no expiry: `{ "value": "off", "ts": 1772899200 }`.
The device sends it at boot, after each command that ran, and after each connection.
The order is: move the pin, then publish `state`, then publish `result`.

## 4. Code

| Where | What |
|---|---|
| `fak-core/src/gauge.rs` | `GaugeSpec` (name, unit, range), which `LatestGauge::new` takes |
| `fak-core/src/actionable.rs` (new) | `SwitchState`, `Actionable`, `Actionables` (replaces `ActionableIds`), the parser of a command, and the `result` and `state` payloads |
| `fak-core/src/meta.rs` (new) | The `identity`, `capabilities` and `metrics` payloads |
| `fak-core/src/topics.rs` | The new topics |
| `fak-core/src/cfg.rs`, `build.rs` | The `zone` rule |
| `fak-esp/src/mqtt.rs` | The second handler, and the new messages in the thread |
| `fak-esp/src/metrics.rs` (new) | Reads the metrics and sends them, as a task |
| `fak-esp/src/switch.rs` (new) | Drives the switches from the commands, as a task |
| `examples/switch_bench.rs` (new) | The bench firmware: one switch on the LED of the board |

The command payload is parsed without recursion, like `config/desired`.
Each new task gets a `TaskFault`, and a row in `docs/error-codes.md`.

## 5. Proof

Host tests cover every payload, rule and refusal. The gate passes.

On the board, with the real broker:

1. Each topic has the expected payload, retain flag and properties.
2. A subscriber that connects later gets `identity`, `capabilities` and `state`, and gets no `metrics`.
3. Valid, invalid, oversized and retained commands, with and without reply properties.
4. A command sent while the device is off arrives once if it has not expired, and never if it has.
5. The device recovers from a broker restart.
6. `config/desired` still works, and the saved calibration is the same at the end.
7. One hour of use: no restart, and `heap_min_free` stops falling.

The buzzer is disconnected tonight, so sound is not checked.

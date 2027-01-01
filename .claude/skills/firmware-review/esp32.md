# Angle: ESP32 and ESP-IDF

Sources, in this order: the ESP-IDF source and `docs/en` at the version in `paths.txt`, the esp-mqtt and esp-rs sources listed there, then the data sheet and Technical Reference Manual.
Use `search_espressif_sources` (load it with ToolSearch) only for what those don't answer, at most 6 times: it has an hourly quota.

## Owns

- **sdkconfig:** the generated file against `sdkconfig.defaults`. Watchdogs, panic, brownout, core dump, stacks, log levels, and options an unattended device needs.
- **WiFi:** init order, power save, reconnection, disconnect reasons, TX power.
- **esp-mqtt:** callback rules, task stack, outbox, sessions, buffer and packet sizes, chunked messages, each raw call.
- **NVS:** sizes, key limits, commit, recovery of a damaged partition.
- **ADC:** attenuation, real range, calibration scheme, what the wrapper returns.
- **GPIO and LEDC:** strapping, USB and flash pins, drive strength, clock and resolution.
- **FreeRTOS:** stack units, priorities against the WiFi and lwIP tasks, watchdog subscription.
- **SNTP:** server count, retry timing against the code's own deadline, sync status.
- **Flash:** partition table, flash size, OTA, size margin, reset reason.
- **Wrappers:** defaults that `..Default::default()` hides in `esp-idf-svc` and `esp-idf-hal`. Read the `Default` impl of each config struct the code builds.

## Belongs to others

- Whether a sensor value is plausible, and what to do on a fault: embedded.
- Rust idiom, comments and docs: rust.

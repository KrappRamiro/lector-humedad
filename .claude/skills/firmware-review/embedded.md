# Angle: embedded practice, on any chip

Sources: the [Embedded Rust Book](https://docs.rust-embedded.org/book/), `embedded-hal` docs, the ideas of MISRA C and BARR-C that make sense in Rust, sensor data sheets, and the MQTT 5 specification for what a device must do.

## Owns

- **Sensor values:** plausibility, disconnected or shorted sensor, outliers, sampling, rounding, and whether a change of unit reaches every stored value, constant and example.
- **Fault policy:** what each failure does, restart loops and backoff, and how the user finds out without USB.
- **Hangs:** which loop or thread can stop without anyone noticing, and what the user would still see.
- **Memory over months:** stack budget, fragmentation, allocations in periodic loops, unbounded queues.
- **Time:** monotonic versus wall clock, wraparound, a timeout on every wait, blocking work in the cooperative loop.
- **Stored data:** wear, atomicity under power loss, validation when read back, and whether a change of unit or format makes old values wrong.
- **Concurrency:** data shared between threads, lost signals, work done in callbacks.
- **Hardware separation** and safe outputs at boot and after a fault.
- **Network input** as untrusted data, and days without network.

## Belongs to others

- The ESP-IDF option or driver call that implements a policy: esp32. Name the policy gap, and leave the option to them.
- The range, accuracy and saturation of the ADC: esp32.
- Rust idiom, comments and docs: rust.

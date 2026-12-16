# Hex fault codes, Morse and the buzzer

Branch `feat/fak-esp`, PR #1. Comes from the user's PR comments of 2026-12-16.
Every task ends with the gate green and one commit:
`devenv test --no-tui` (runs `cargo test-core`, clippy on the workspace with all features, and clippy on `fak-esp` with no features), then `devenv shell clippy-pedantic` with no warnings.

## Task A: fault codes in hex (fak-core)

- [ ] `Fault`'s `Display` writes `E-{:02X}`: two uppercase hex digits.
- [ ] Each area takes whole blocks of 16 codes: one for Boot, WiFi, SNTP, MQTT and Task, three for Hardware, eight for Device. `E-00` stays free and reserved for a future error, and the module doc says so.

  | Area | Block | Codes |
  |---|---|---|
  | Boot | `0x01` to `0x0F` | LogLevels 01, Peripherals 02, EventLoop 03, Nvs 04 |
  | WiFi | `0x10` to `0x1F` | CreateDriver 10 ... LinkLost 1B (12 variants, same order) |
  | SNTP | `0x20` to `0x2F` | Start 20, Timeout 21, Clock 22 |
  | MQTT | `0x30` to `0x3F` | Client 30, Thread 31, BrokerTimeout 32, CommandName 33 |
  | Hardware | `0x40` to `0x6F` | display 40 to 47 (ClkPin 40, DioPin 41, Init 42), ADC 48 to 4F (Adc1 48, MoistureChannel 49), buzzer 50 to 57 (Task C) |
  | Task | `0x70` to `0x7F` | Sensor 70, Display 71, Publish 72 |
  | Device | `0x80` to `0xFF` | `DeviceFault::new` accepts `0x80..=0xFF` only |

  Task was not in the user's first proposal; the user chose Hardware `0x40` to `0x6F` and Task `0x70` to `0x7F`.
- [ ] Codes are written in hex literals (`0x1B`) in `code()` and the tests.
  Each enum's doc and each variant doc give the code as `E-1B`.
- [ ] `DeviceFaultError::OutOfRange` message: "device fault code {code:#04X} is outside 0x80 to 0xFF".
- [ ] Tests: one block check per area (`codes_lie_in_their_block`), plus the display, ADC and buzzer sub-ranges of Hardware, uniqueness across areas, the pinned table, `Display` strings (`E-04`, `E-17` for Associate, `E-2A`-style letters with a `DeviceFault` like `0xAB`), `DeviceFault` bounds `0x7F` rejected and `0x80`, `0xFF` accepted.
- [ ] TM1637: the crate font (`tm1637-embedded-hal` 0.5.3, `mappings.rs:600-651`) has no uppercase `D` (draws blank) and its `B` is the same glyph as `8` (`0x7F`).
  `display/tm1637.rs` draws the fault text with `B` and `D` mapped to lowercase `b` and `d`, which the font has.
- [ ] Update every place that quotes the old table: `CLAUDE.md:21` and `:156`, `src/main.rs:61` (TxPower becomes `0x16`, so the text `E-16` stays right), `fak-core/src/readout.rs:15`, `fak-esp/src/lib.rs` (`E-NN`).
  Find the rest with `grep -rn 'E-[0-9]'` outside `target/` and old plans.

## Task B: Morse (fak-core, pure logic)

- [ ] New module `fak-core/src/morse.rs`.
  - `pub const UNIT_MS: u32`: the one place that sets the Morse unit in milliseconds (100 ms, about 12 words per minute).
  - `pub struct Step { pub on: bool, pub units: u8 }`.
  - `pub fn steps(fault: Fault) -> impl Iterator<Item = Step>`: the two hex digits of `fault.code()` (the `E-` doesn't sound), ITU-R M.1677 symbols, dot 1, dash 3, element gap 1, character gap 3, repetition gap 7, the whole code `REPEATS = 3` times.
    No allocation: chained iterators over a `&'static str` table.
  - `pub trait Beeper { type Error: Debug; fn set(&mut self, on: bool) -> Result<(), Self::Error>; }`.
  - `pub fn play<B: Beeper>(beeper, steps, wait: impl FnMut(u32))`: `set(step.on)` then `wait(units * UNIT_MS)` per step, `set(false)` at the end. The first `set` error stops it and is returned, after one try of `set(false)` so the tone doesn't stay on.
  - `pub struct NoBeeper` (`Error = Infallible`, `set` does nothing): for a device without a buzzer, so `restart::fail` always takes a beeper.
- [ ] Tests, against a hand-written ITU table: each of the 16 hex digits, the gaps between elements and characters, total units of a known code, three repetitions with the 7-unit gap, and `play` with a fake beeper that records calls (and one that fails).

## Task C: buzzer module (fak-esp), active and passive

- [ ] Feature `buzzer` in `fak-esp/Cargo.toml`; root `Cargo.toml` enables it. File `fak-esp/src/buzzer.rs`.
- [ ] `ActiveBuzzer`: `PinDriver::output`, `set_low` at setup, `set(on)` drives the pin high or low.
- [ ] `PassiveBuzzer`: `LedcTimerDriver::new(timer, &TimerConfig::default().frequency(Hertz(PASSIVE_FREQUENCY_HZ)))` and `LedcDriver::new(channel, &timer, pin)`, low-speed only (`LedcTimer<SpeedMode = LowSpeed>`).
  It owns both drivers, channel field first, so the channel drops before the timer: dropping the timer calls `ledc_timer_rst` (`ledc.rs:171-177`) and nothing in the types enforces the order.
  Bounds: `T: LedcTimer<SpeedMode = LowSpeed> + 'static` and `C: LedcChannel<SpeedMode = LowSpeed> + 'static`.
  `set(true)` sets duty to half of `get_max_duty()`, `set(false)` sets 0. `PASSIVE_FREQUENCY_HZ = 2700`, with a comment that it is tuned per buzzer.
  API checked in the esp-idf-hal 0.48.0 source: `ledc.rs:106`, `:198`, `:280`, `:630-663`.
- [ ] `BuzzerError { Pin, Timer, Channel }` with `fault()`: new `HardwareFault::BuzzerPin` (`E-50`), `BuzzerTimer` (`E-51`), `BuzzerChannel` (`E-52`).
- [ ] `restart.rs`:
  - `fail_early(fault, reason)`: no display, no buzzer. Logs, waits `SILENT_PAUSE_MS` (10 s, as now) so a failing boot doesn't restart in a tight loop, restarts.
  - `fail_sounding(buzzer: &mut impl Beeper, fault, reason)`: logs, plays the Morse code with `FreeRtos::delay_ms` as the wait, then waits whatever is left of `SILENT_PAUSE_MS` (a short code like `0xEE` lasts 2.9 s), then restarts.
    A buzzer error is logged and the rest of the pause still runs.
  - `restart.rs` names only `fak_core::morse::Beeper`, never `buzzer::*`, so it builds without the `buzzer` feature.
  - `fail(screen, buzzer, fault, reason)`: shows the code, then `fail_sounding`.
- [ ] `main.rs` order: peripherals, buzzer, display. A buzzer failure can't sound or show, so it uses `fail_early`.
  A display failure sounds its code (`fail_sounding`): the dark-display case becomes audible.
  `PassiveBuzzer` on GPIO10 with LEDC timer0 and channel0 (the user's buzzer is passive); the `ActiveBuzzer` line stays commented with a note.
- [ ] Pin GPIO10: not ADC (0 to 4), not strapping (2, 8, 9), not the display (5, 6), not UART (20, 21).

## Task D: docs

- [ ] `CLAUDE.md`: Layout (`:12` restart helpers, feature `buzzer`, the code table in hex), the debugging trap at `:155` (display codes are now `E-40` to `E-42`, and they sound), Hardware (buzzer on GPIO10, wiring of each type, GPIO current limit), the debugging trap about which failures show or sound.
- [ ] `fak-esp/src/lib.rs`: module list, features, example with the buzzer.
  The gate never compiles that `no_run` example (clippy skips doctests, `test-core` covers only fak-core): check it by hand against the new signatures.
- [ ] `display/tm1637.rs` `DisplayError::fault` doc: the codes sound instead of showing. `fault.rs:4`: `E-00` is reserved for a future error.
- [ ] Spec `docs/superpowers/specs/2026-12-11-fak-esp-design.md`, the code table near line 915: one line saying it is superseded by `fak-core/src/fault.rs`.

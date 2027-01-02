# Startup melody

**Goal:** the buzzer plays the "1-up" jingle of Kirby Super Star when a device that was just powered on finishes its setup.

**Architecture:** `fak-core` holds the notes and the function that plays them, with host tests. `fak-esp` lets `PassiveBuzzer` change its tone. `main.rs` decides when to play.

Source of the sound: https://sounds.spriters-resource.com/snes/kirbysuperstar/asset/412899/ (`062-1up.wav`).

## Decisions

- Single notes, one at a time. Playing the samples of the WAV with a 32 kHz PWM was tested on the board on 2027-01-01, and the user found the single notes much better. Don't add recorded audio to the repo: it is public.
- It plays only when `ResetReason::get()` is `PowerOn`, so the restart after a failure stays silent. If the first boot fails, the boot that recovers is silent too.
  A flash or `espflash reset` gives `USBPeripheral`, so it is silent.
  The reset button probably gives `PowerOn` as well (inferred, Task 3 checks it), and `ResetReason` can't tell it from plugging in the USB.
- It plays after the last setup step that can fail, right before `tasks::run_until_exit`. It blocks `main` for about 0.9 s.
- A failure of the melody only logs a warning.
- Every duration is a multiple of 10 ms, because `CONFIG_FREERTOS_HZ` is 100 and `FreeRtos::delay_ms` rounds up to whole ticks.
- The tone always goes back to `BUZZER_FREQUENCY_HZ`, also after an error, so the Morse of a fault code sounds the same as before.

## The notes

| Hz | 1175 | 1568 | 1976 | 2349 | rest | 3136 | 2960 | 3136 | rest | 2093 | 2217 | 2349 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| ms | 90 | 90 | 90 | 110 | 70 | 30 | 50 | 60 | 70 | 30 | 50 | 170 |

These are the lengths the board test played, after the rounding to ticks. Total: 910 ms.

## Task 1: the melody in `fak-core`

Files: create `fak-core/src/melody.rs`, add `pub mod melody;` to `fak-core/src/lib.rs`.

- [x] **Step 1: the types and the notes.**
  - `pub enum Note { Tone { hertz: u32, millis: u32 }, Rest { millis: u32 } }`, deriving `Debug, Clone, Copy, PartialEq, Eq`.
  - `pub const ONE_UP: [Note; 12]`, from the table above.
  - `pub const fn millis(self) -> u32` on `Note`, and the private `const fn`s `tone` and `rest`, so the constant reads as a table.
  - The lints need docs on every public item, variant and field.
  - Tests: `one_up_lasts_910_ms`, `one_up_lengths_are_whole_ticks` (each length is a multiple of 10 and above 0) and `one_up_tones_are_audible` (100 to 20000 Hz).
- [x] **Step 2: the trait and the player.**
  - `pub trait Tunable: Beeper`, with `fn set_tone(&mut self, hertz: u32) -> Result<(), Self::Error>` and `fn reset_tone(&mut self) -> Result<(), Self::Error>`, which goes back to the buzzer's own tone.
  - `pub fn play<B: Tunable>(buzzer: &mut B, notes: &[Note], wait: impl FnMut(u32)) -> Result<(), B::Error>`.
    A tone calls `set_tone`, `set(true)`, `wait`. A rest calls `set(false)`, `wait`.
    At the end, and after the first error, it calls `set(false)` and then `reset_tone()`, both even if one of them fails. It returns the first error: keep the three results and return `played.and(silenced).and(restored)`. The lints forbid `let _ = ...` here.
  - The lints need an `# Errors` section on `set_tone`, `reset_tone` and `play`.
  - Tests with a fake buzzer that records the calls. Its error names the call that failed, and several calls can fail, unlike the `FakeBeeper` of `morse.rs`:
    `play_sounds_each_note_and_restores_the_tone` (one tone, one rest, the exact calls and waits),
    `play_silences_and_restores_after_an_error` (fail at `set_tone` and at `set(true)`, and no `wait` runs after it),
    `play_returns_the_first_error` (the note and the cleanup both fail), `play_reports_a_tone_it_could_not_restore` (only `reset_tone` fails),
    `play_restores_the_tone_when_silencing_fails` and `play_of_no_notes_leaves_the_buzzer_off`.
- [x] **Step 3: gate, review, commit.**

Check of steps 1 and 2: `cargo test-core melody`, all tests pass.

## Task 2: `PassiveBuzzer` changes its tone

Files: `fak-esp/src/buzzer.rs`.

- [ ] **Step 1: implement `Tunable`.**
  - Rename the field `_timer` to `timer` and add `frequency_hz: u32`, the tone given to `new`. `channel` stays the first field, because it must drop before the timer.
  - `set_tone` calls `self.timer.set_frequency(Hertz(hertz))`, which exists in `esp-idf-hal` 0.48.0 (`ledc.rs:156`). `reset_tone` calls `set_tone(self.frequency_hz)`.
  - `ActiveBuzzer` doesn't implement `Tunable`: its oscillator has one fixed tone.
  - Update the module doc, which says the buzzer only sounds fault codes, and the doc of `channel`, which names `_timer`.
  - Check: `cargo clippy --release -p fak-esp --all-features`, no warnings.
- [ ] **Step 2: gate, review, commit.**

## Task 3: play it at power-on

Files: `src/main.rs`, `CLAUDE.md`.

- [ ] **Step 1: play `ONE_UP`** right before `tasks::run_until_exit`, if `ResetReason::get()` is `PowerOn`, with `FreeRtos::delay_ms` as the wait. On an error, `log::warn!`.
  The comment about `ActiveBuzzer` in `main.rs` must say that an active buzzer also needs the melody call removed, because it isn't `Tunable`.
- [ ] **Step 2: test on the board.**
  A silent boot counts only after the display shows a reading, because a boot that fails before the melody is silent too.
  1. Flash: silent.
  2. Unplug and plug the USB: the melody sounds once, after the network is up.
  3. Press the reset button: note whether it sounds.
  4. Power-cycle, hear the melody, then turn the access point off. After 3 minutes (`DOWN_LIMIT`) `E-1B` sounds.
     Leave it off: the next boot fails with `E-17`, in a boot that never changed the tone. Both codes must have the same pitch.
  5. Turn the access point on again: the device recovers and stays silent.
- [ ] **Step 3: gate, review, commit.** `CLAUDE.md` gets the melody in Layout and in the buzzer's description, the note about `ActiveBuzzer`, and under Buzzer that single notes sounded better than PWM samples.

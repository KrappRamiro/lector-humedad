---
name: buzzer-audio
description: Use when adding, changing or debugging any sound of the buzzer, such as a melody, a jingle, an alert or a tone. Also when turning a WAV, MP3, MIDI or a song into notes, when a sound is weak, out of tune, unclear or silent on the device, when choosing a frequency in hertz, or when a new buzzer is wired.
---

# Buzzer audio

The passive buzzer plays **one note at a time**, and only a part of the range sounds like the note you asked for.
So a sound is a list of notes chosen for this buzzer, not a copy of the original.

Run the scripts from the root of the repo, with `S=.claude/skills/buzzer-audio/scripts` in each Bash call: variables don't survive between calls.
Python goes through `bash $S/py.sh`, which brings numpy from Nix. Write output files to the scratchpad, never to the repo.

## Which notes sound well

| Range | Notes | What you hear | Use it for |
|---|---|---|---|
| below 1300 Hz | up to D#6 | Only harmonics, 10 to 30 dB louder than the note. It seems to be another note. | Avoid. Up to 90 ms is acceptable inside a fast run |
| 1300 to 1900 Hz | E6 to A#6 | The harmonics are louder, but quick notes still sound right | Notes of up to 90 ms. One of 150 ms also passed |
| 1900 to 2600 Hz | B6 to D#7 | The octave above is louder. Still in tune. | Any note |
| 2600 to 5300 Hz | E7 to E8 | The note itself, clear | Any note, the best range |
| above 5300 Hz | F8 and up | Measured up to 6271 Hz: loud, but shrill | Avoid |

Each semitone is in [response.md](response.md).

**If a melody has a note below 1300 Hz outside a fast run, or a note below 1900 Hz longer than 150 ms**, move it up:

1. Move the whole melody up by octaves, which keeps every interval. Use the smallest move after which `melody.py` prints no `TOO LOW` and every note over 90 ms is at 1900 Hz or more.
2. If that pushes the top above 5300 Hz, move each phrase by its own number of octaves. Notes keep their names.
3. If a jump between phrases sounds wrong, replace the note at the joint with another one of the same chord.

The user's verdicts on the device, which the limits come from:

| Melody | Lowest note | Sound below 1900 Hz | Verdict |
|---|---|---|---|
| `PAUSE` | E6, 1319 Hz | 63 % | Good |
| `DOOR` | F6, 1397 Hz | 55 % | Good |
| `GET_TREASURE` | F6, 1397 Hz | 54 % | Good |
| `HELPER` | C6, 1047 Hz, in quick runs | 49 % | Good |
| `COPY_ABILITY`, first version | E5, 659 Hz | 76 % | Bad. It was moved up one or two octaves |
| `COPY_ABILITY`, now | C7, 2093 Hz | 0 % | Good |

So the percentage alone decides nothing: `HELPER` and `PAUSE` pass with a lot of low sound. How low the notes go, and how long they last, matters more.

## From a file to notes

1. **See what is in it:** `bash $S/py.sh $S/tracks.py <file.wav>` prints the strongest notes every 10 ms.
   Convert other formats first: `nix shell nixpkgs#ffmpeg -c ffmpeg -i in.mp3 out.wav`.
   For a MIDI file, read its notes and its own tempo event. 500000 µs per quarter note is only the default when there is none.
2. **Choose one voice.** Take the one that a person would hum, usually the highest loud one.
   - A short second note against a long one: play it as a grace note before the long one (C7 30 ms, C#7 50 ms, D7 170 ms).
   - A chord: play its notes quickly, one after another, 20 to 50 ms each.
   - Bells and metallic sounds: a partial at 2.67 times the note is normal. The note is the lower one.
   - Leave out the echo at the end, the low slides, and a hum that stays under the notes: where only the hum sounds, write a rest.
   - Keep a short neighbor note if it lasts 30 ms or more. Under that it is usually the window of 32 ms mixing two notes.
3. **Round each length to 10 ms.** That is the step of `tracks.py`, so a finer length would be a guess. The player itself waits with 1 µs of resolution. A note of 30 ms or more is clearer.
4. **Check and generate the Rust:**

   ```bash
   bash $S/py.sh $S/melody.py DOOR "E7 30 C#7 30 D7 30 - 70 B6 30" --source in.wav --preview <scratchpad>/door.wav
   ```

   `-` is a rest, and sharps are written `A#6`, never as flats. It marks each note that this buzzer plays badly, writes a square-wave preview, and prints the constant.
   `--source` checks that each note is in the file at its time. It doesn't find notes that you left out.
   `--transpose 12` moves every note up an octave after that check, so write the notes as they are in the file.

Don't play the samples of the file with PWM. It was tested at 32 kHz, the chip kept up, and the user found single notes much better.

Don't add recorded audio to the repo. It is public, and the recordings belong to their owners. Write a doc comment with the name of the source file, and how the melody differs from it. `melody.py` doesn't print one.

## Where the code goes

- Melodies: one module per source, `fak-core/src/melody/<source>.rs`, used as `kirby::DOOR`.
  The source is the game, song or product the sounds come from. A sound of our own goes in `device.rs`.
  A new module needs `pub mod <source>;` in `melody.rs`, `use super::{Note, rest, tone};`, and the test block of `kirby.rs` with its own `MELODIES` table.
  Each melody has a row in that table. The test checks its total length, and a tone outside 100 to 20000 Hz fails the build. Only `melody.py` checks whether this buzzer plays it well.
- During the setup in `main.rs`: `sound::play_blocking(&mut buzzer, &kirby::DOOR)`. Nothing else runs until it ends.
- While the tasks run: `sounds.play(&kirby::DOOR)`, which returns at once. `SoundQueue::run` is the task that owns the buzzer, and plays up to 4 waiting melodies in order.
  Never call `play_blocking` inside a task: it stops the sensor and the display.
- **A new event from a library task:** the task takes a callback, like `wifi::monitor` and `device_config::config_loop`, and `main.rs` chooses the sound in it.
- `melody::play` is the `async` player under both. When a task ends in the middle of a melody, dropping its future silences the buzzer and restores the tone of the fault codes.
  Like any future, it does nothing until something awaits it: `drop(melody::play(...))` is silent.
- All of them need a `Tunable` buzzer, so not an `ActiveBuzzer`.
- A sound that fails only logs a warning. It never restarts the device.
- Play it every time the event happens. Add a condition only if the user asks for one.
- LEDC runs with 10 bits of resolution, which allows 100 to 20000 Hz. With 8 bits, `set_tone` fails below 306 Hz.

## Test on the device

The user's ear decides. The microphone tells you whether the right notes came out.
The permission to use the microphone and the serial port, and its limits, are in `CLAUDE.md`, "Debugging on the device".

```bash
# Plays a snippet right after the buzzer setup, without waiting for WiFi. It restores main.rs when it ends.
bash $S/board.sh build <snippet.rs> <scratchpad>/demo.elf
# Flashes, records 8 s with the microphone, and leaves the mute as it was. It also saves <out>.log, the serial log.
bash $S/board.sh hear <scratchpad>/demo.elf 8 <scratchpad>/demo.wav
# The notes that sounded, with their times.
bash $S/py.sh $S/heard.py <scratchpad>/demo.wav
```

Snippet, which repeats the sound so the user can compare. The reset button starts it again:

```rust
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_secs(2));
        sound::play_blocking(&mut buzzer, &kirby::DOOR);
    }
```

To hear a sound of an event, trigger the event. For the WiFi ones, add a temporary task to `main.rs` that calls `esp_wifi_disconnect()` after some seconds: `wifi::monitor` notices within 5 s and reconnects.

- **Silence, or an unexpected sound:** read the serial log of the same boot. Beeps on one tone, 2048 Hz, are a fault code in Morse.
- **A missing low note in `heard.py`** is the weak range of the table, not a bug.
- Delete the recordings when you finish, and flash the normal firmware: `cargo run --release`.
- Then ask the user which ones sound good. Commit after they answer.

## A new buzzer, or another board

The table is valid only for this buzzer (42 ohm coil, transistor from 5 V; the circuit is in `CLAUDE.md`). To measure another one:

```bash
bash $S/board.sh build $S/sweep.rs <scratchpad>/sweep.elf
bash $S/board.sh hear <scratchpad>/sweep.elf 12 <scratchpad>/sweep.wav
bash $S/py.sh $S/response.py <scratchpad>/sweep.wav
```

Update `response.md`, the table above, the limits at the top of `melody.py` and, if the loudest tone changed, `BUZZER_FREQUENCY_HZ`.
Its circuit comes first: tens of ohms between its pins means a coil, which needs the transistor.

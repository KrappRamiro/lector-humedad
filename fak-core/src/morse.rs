//! The Morse code of a [`Fault`], as on and off steps for a buzzer.
//!
//! Only the two hex digits of the code sound, not the `E-`.
//! The symbols follow ITU-R M.1677, and every duration is a whole number of units:
//! a dot is 1 unit, a dash 3, the gap inside a character 1, between characters 3, and between repetitions 7.
//! The whole code sounds [`REPEATS`] times.
//!
//! [`play`] drives a [`Beeper`] through the steps.
//! It takes the wait as a parameter, so the tests run it on the PC with a fake buzzer.
//!
//! Build the steps with [`steps`], then give them to [`play`] with a buzzer and a function that waits.
//! This example uses a fake buzzer that records every call, and a wait that adds up the time:
//!
//! ```
//! use core::convert::Infallible;
//! use fak_core::fault::{Fault, WifiFault};
//! use fak_core::morse::{Beeper, play, steps};
//!
//! struct Recorder(Vec<bool>);
//!
//! impl Beeper for Recorder {
//!     type Error = Infallible;
//!
//!     fn set(&mut self, on: bool) -> Result<(), Self::Error> {
//!         self.0.push(on);
//!         Ok(())
//!     }
//! }
//!
//! let mut buzzer = Recorder(Vec::new());
//! let mut waited_ms = 0;
//! // E-1B: "1" is .---- and "B" is -...
//! let fault = Fault::Wifi(WifiFault::LinkLost);
//! assert!(play(&mut buzzer, steps(fault), |ms| waited_ms += ms).is_ok());
//!
//! // 101 units of 100 ms: three repetitions of 29 units, and two gaps of 7.
//! assert_eq!(waited_ms, 10_100);
//! // The sequence starts with a sound, and `play` ends by switching the buzzer off.
//! assert_eq!(buzzer.0.first(), Some(&true));
//! assert_eq!(buzzer.0.last(), Some(&false));
//! ```

use core::fmt::Debug;

use crate::fault::Fault;

/// The length of one Morse unit, in milliseconds.
/// 100 ms is about 12 words per minute, slow enough to read by ear.
pub const UNIT_MS: u32 = 100;

/// How many times the code sounds.
pub const REPEATS: u8 = 3;

/// A dot, in units.
const DOT: u8 = 1;
/// A dash, in units.
const DASH: u8 = 3;
/// The silence between two elements of one character, in units.
const ELEMENT_GAP: u8 = 1;
/// The silence between two characters, in units.
const CHARACTER_GAP: u8 = 3;
/// The silence between two repetitions of the code, in units.
const REPEAT_GAP: u8 = 7;

/// The ITU-R M.1677 symbol of each hex digit, indexed by its value.
const SYMBOLS: [&str; 16] = [
    "-----", ".----", "..---", "...--", "....-", ".....", "-....", "--...", "---..", "----.", ".-",
    "-...", "-.-.", "-..", ".", "..-.",
];

/// One step of the sequence: the buzzer on or off for a number of units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// Whether the buzzer sounds during this step.
    pub on: bool,
    /// How long the step lasts, in units of [`UNIT_MS`].
    pub units: u8,
}

/// The steps that sound `fault`'s code [`REPEATS`] times.
/// The sequence starts and ends with a sound, so it has no leading or trailing silence.
pub fn steps(fault: Fault) -> impl Iterator<Item = Step> {
    let code = fault.code();
    let digits = [code >> 4, code & 0x0F];
    (0..REPEATS).flat_map(move |repeat| {
        digits
            .into_iter()
            .enumerate()
            .flat_map(move |(digit_index, digit)| {
                SYMBOLS[usize::from(digit)].bytes().enumerate().flat_map(
                    move |(element_index, element)| {
                        // The silence before this element: none before the very first one.
                        let gap = if element_index > 0 {
                            ELEMENT_GAP
                        } else if digit_index > 0 {
                            CHARACTER_GAP
                        } else if repeat > 0 {
                            REPEAT_GAP
                        } else {
                            0
                        };
                        let sound = if element == b'.' { DOT } else { DASH };
                        let silence = Step {
                            on: false,
                            units: gap,
                        };
                        let tone = Step {
                            on: true,
                            units: sound,
                        };
                        [silence, tone].into_iter().filter(|step| step.units > 0)
                    },
                )
            })
    })
}

/// Something that can switch a sound on and off, like a buzzer.
pub trait Beeper {
    /// What a failed switch returns.
    type Error: Debug;

    /// Starts the sound if `on` is true, stops it otherwise.
    ///
    /// # Errors
    ///
    /// Returns the driver error when the hardware rejects the change.
    fn set(&mut self, on: bool) -> Result<(), Self::Error>;
}

/// A [`Beeper`] for a device without a buzzer: [`set`](Beeper::set) does nothing.
/// [`play`] still waits every step, so the timing stays the same.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoBeeper;

impl Beeper for NoBeeper {
    type Error = core::convert::Infallible;

    fn set(&mut self, _on: bool) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Sounds `steps` on `beeper`, then switches it off.
/// For each step it calls `set`, then `wait` with the step's length in milliseconds.
///
/// # Errors
///
/// Returns the first error of `set`, and stops there.
/// Before it returns, it tries `set(false)` once, so the tone doesn't stay on.
pub fn play<B: Beeper>(
    beeper: &mut B,
    steps: impl IntoIterator<Item = Step>,
    mut wait: impl FnMut(u32),
) -> Result<(), B::Error> {
    for step in steps {
        if let Err(e) = beeper.set(step.on) {
            // The first error is the one returned, so the result of this try is dropped.
            drop(beeper.set(false));
            return Err(e);
        }
        wait(u32::from(step.units) * UNIT_MS);
    }
    beeper.set(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::{BootFault, DeviceFault, TaskFault, WifiFault};

    /// ITU-R M.1677, written by hand from the standard, not taken from `SYMBOLS`.
    const ITU: [(u8, &str); 16] = [
        (0x0, "-----"),
        (0x1, ".----"),
        (0x2, "..---"),
        (0x3, "...--"),
        (0x4, "....-"),
        (0x5, "....."),
        (0x6, "-...."),
        (0x7, "--..."),
        (0x8, "---.."),
        (0x9, "----."),
        (0xA, ".-"),
        (0xB, "-..."),
        (0xC, "-.-."),
        (0xD, "-.."),
        (0xE, "."),
        (0xF, "..-."),
    ];

    /// Writes steps back as text: `.` and `-` for sounds, nothing for an element gap,
    /// a space for a character gap and ` / ` for a repetition gap.
    /// Panics on any other length, so a wrong duration fails the test.
    fn as_text(steps: impl Iterator<Item = Step>) -> String {
        steps
            .map(|step| match (step.on, step.units) {
                (true, 1) => ".",
                (true, 3) => "-",
                (false, 1) => "",
                (false, 3) => " ",
                (false, 7) => " / ",
                other => panic!("unexpected step {other:?}"),
            })
            .collect()
    }

    fn device(code: u8) -> Fault {
        match DeviceFault::new(code) {
            Ok(f) => Fault::Device(f),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn every_low_digit_matches_itu() {
        // 0xF0 to 0xFF: the high digit is always F, and the low digit runs through all 16.
        let high = ITU[0xF].1;
        for (digit, symbol) in ITU {
            let one = as_text(steps(device(0xF0 | digit)).take_while(|s| s.units != REPEAT_GAP));
            assert_eq!(one, format!("{high} {symbol}"), "digit {digit:X}");
        }
    }

    #[test]
    fn every_high_digit_matches_itu() {
        let first_of =
            |fault: Fault| as_text(steps(fault).take_while(|s| s.units != CHARACTER_GAP || s.on));
        // The high digits 0, 1, 8 and F come from a boot, a WiFi, a task and a device fault.
        // `every_low_digit_matches_itu` already checks the symbol of every digit.
        let faults = [
            Fault::Boot(BootFault::Nvs),
            Fault::Wifi(WifiFault::Associate),
            Fault::Task(TaskFault::Sensor),
            device(0xF0),
        ];
        for fault in faults {
            let high = fault.code() >> 4;
            assert_eq!(first_of(fault), ITU[usize::from(high)].1);
        }
    }

    #[test]
    fn element_and_character_gaps() {
        // 0x1B: "1" is .---- and "B" is -...
        let got: Vec<Step> = steps(Fault::Wifi(WifiFault::LinkLost)).take(19).collect();
        let on = |units| Step { on: true, units };
        let off = |units| Step { on: false, units };
        let want = [
            on(1),
            off(1),
            on(3),
            off(1),
            on(3),
            off(1),
            on(3),
            off(1),
            on(3),
            off(3),
            on(3),
            off(1),
            on(1),
            off(1),
            on(1),
            off(1),
            on(1),
            off(7),
            on(1),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn repeats_three_times() {
        let text = as_text(steps(device(0xFA)));
        assert_eq!(text, "..-. .- / ..-. .- / ..-. .-");
    }

    #[test]
    fn total_length() {
        // "F" ..-. : 1 + 1 + 1 + 1 + 3 + 1 + 1 = 9. "A" .- : 1 + 1 + 3 = 5.
        // One repetition: 9 + 3 + 5 = 17. Three of them with two gaps of 7: 51 + 14 = 65.
        let units: u32 = steps(device(0xFA)).map(|s| u32::from(s.units)).sum();
        assert_eq!(units, 65);
    }

    #[test]
    fn starts_and_ends_with_sound() {
        let all: Vec<Step> = steps(Fault::Boot(BootFault::Peripherals)).collect();
        assert!(all.first().is_some_and(|s| s.on));
        assert!(all.last().is_some_and(|s| s.on));
    }

    /// A buzzer that writes down every call that works, and fails only at call number `fail_at`, counted from 0.
    #[derive(Default)]
    struct FakeBeeper {
        calls: Vec<bool>,
        attempts: usize,
        fail_at: Option<usize>,
    }

    impl Beeper for FakeBeeper {
        type Error = &'static str;

        fn set(&mut self, on: bool) -> Result<(), Self::Error> {
            let attempt = self.attempts;
            self.attempts += 1;
            if self.fail_at == Some(attempt) {
                return Err("broken");
            }
            self.calls.push(on);
            Ok(())
        }
    }

    #[test]
    fn play_sets_then_waits_and_ends_off() {
        let mut beeper = FakeBeeper::default();
        let mut waits = Vec::new();
        let sequence = [
            Step { on: true, units: 1 },
            Step {
                on: false,
                units: 3,
            },
            Step { on: true, units: 3 },
        ];
        assert_eq!(play(&mut beeper, sequence, |ms| waits.push(ms)), Ok(()));
        assert_eq!(beeper.calls, [true, false, true, false]);
        assert_eq!(waits, [UNIT_MS, 3 * UNIT_MS, 3 * UNIT_MS]);
    }

    #[test]
    fn play_waits_the_whole_sequence() {
        let mut beeper = FakeBeeper::default();
        let mut total = 0;
        let fault = device(0xFA);
        assert_eq!(play(&mut beeper, steps(fault), |ms| total += ms), Ok(()));
        assert_eq!(total, 65 * UNIT_MS);
    }

    #[test]
    fn play_stops_at_the_first_error() {
        let mut beeper = FakeBeeper {
            fail_at: Some(1),
            ..FakeBeeper::default()
        };
        let mut waits = 0;
        let result = play(&mut beeper, steps(device(0xFA)), |_| waits += 1);
        assert_eq!(result, Err("broken"));
        // The call that failed is not recorded; the `false` after it is the try to stop the tone.
        assert_eq!(beeper.calls, [true, false]);
        assert_eq!(waits, 1);
    }

    #[test]
    fn no_beeper_waits_like_a_buzzer() {
        let mut total = 0;
        assert_eq!(
            play(&mut NoBeeper, steps(device(0xFA)), |ms| total += ms),
            Ok(())
        );
        assert_eq!(total, 65 * UNIT_MS);
    }
}

//! Short melodies for a buzzer that can change its tone.
//!
//! [`play`] drives a [`Tunable`] buzzer through a list of [`Note`]s.
//! Like [`morse::play`](crate::morse::play), it takes the wait as a parameter, so the tests run it on the PC with a fake buzzer.

use crate::morse::Beeper;

/// One step of a melody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    /// The buzzer sounds.
    Tone {
        /// The pitch, in hertz.
        hertz: u32,
        /// How long it sounds, in milliseconds.
        millis: u32,
    },
    /// The buzzer is silent.
    Rest {
        /// How long the silence lasts, in milliseconds.
        millis: u32,
    },
}

impl Note {
    /// How long the note lasts, in milliseconds.
    #[must_use]
    pub const fn millis(self) -> u32 {
        match self {
            Self::Tone { millis, .. } | Self::Rest { millis } => millis,
        }
    }
}

/// Builds a [`Note::Tone`], so a melody reads as a table.
const fn tone(hertz: u32, millis: u32) -> Note {
    Note::Tone { hertz, millis }
}

/// Builds a [`Note::Rest`].
const fn rest(millis: u32) -> Note {
    Note::Rest { millis }
}

/// The "1-up" jingle of Kirby Super Star.
///
/// The notes come from `062-1up.wav` in <https://sounds.spriters-resource.com/snes/kirbysuperstar/asset/412899/>.
/// Every length is a multiple of 10 ms, because the device waits in ticks of 10 ms.
pub const ONE_UP: [Note; 12] = [
    tone(1175, 90),  // D6
    tone(1568, 90),  // G6
    tone(1976, 90),  // B6
    tone(2349, 110), // D7
    rest(70),
    tone(3136, 30), // G7
    tone(2960, 50), // F#7
    tone(3136, 60), // G7
    rest(70),
    tone(2093, 30),  // C7
    tone(2217, 50),  // C#7
    tone(2349, 170), // D7
];

/// A [`Beeper`] that can change its tone, like a passive buzzer.
/// An active buzzer can't be one, because its oscillator has a single fixed tone.
pub trait Tunable: Beeper {
    /// Changes the tone to `hertz`. It doesn't start or stop the sound.
    ///
    /// # Errors
    ///
    /// Returns the driver error when the hardware rejects the change.
    fn set_tone(&mut self, hertz: u32) -> Result<(), Self::Error>;

    /// Goes back to the buzzer's own tone, the one that fault codes sound in.
    ///
    /// # Errors
    ///
    /// Returns the driver error when the hardware rejects the change.
    fn reset_tone(&mut self) -> Result<(), Self::Error>;
}

/// Plays `notes` on `buzzer`, then switches it off and restores its own tone.
/// For each note it calls `wait` with the note's length in milliseconds.
///
/// # Errors
///
/// Returns the first error of the buzzer, and plays no more notes after it.
/// Even then it tries both to switch the buzzer off and to restore the tone.
pub fn play<B: Tunable>(
    buzzer: &mut B,
    notes: &[Note],
    wait: impl FnMut(u32),
) -> Result<(), B::Error> {
    let played = play_notes(buzzer, notes, wait);
    // Both run whatever happened before, so an error doesn't leave the tone on or changed.
    let silenced = buzzer.set(false);
    let restored = buzzer.reset_tone();
    played.and(silenced).and(restored)
}

/// The notes of [`play`], without the cleanup. It stops at the first error.
fn play_notes<B: Tunable>(
    buzzer: &mut B,
    notes: &[Note],
    mut wait: impl FnMut(u32),
) -> Result<(), B::Error> {
    for note in notes {
        match *note {
            Note::Tone { hertz, .. } => {
                buzzer.set_tone(hertz)?;
                buzzer.set(true)?;
            }
            Note::Rest { .. } => buzzer.set(false)?,
        }
        wait(note.millis());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call on the fake buzzer. It is also the error of a call that fails, so a test sees which one failed.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Call {
        On,
        Off,
        SetTone(u32),
        ResetTone,
    }

    /// Records every call, and fails the ones listed in `broken`.
    #[derive(Default)]
    struct FakeBuzzer {
        calls: Vec<Call>,
        broken: Vec<Call>,
    }

    impl FakeBuzzer {
        fn breaking(broken: &[Call]) -> Self {
            Self {
                calls: Vec::new(),
                broken: broken.to_vec(),
            }
        }

        fn record(&mut self, call: Call) -> Result<(), Call> {
            self.calls.push(call);
            if self.broken.contains(&call) {
                Err(call)
            } else {
                Ok(())
            }
        }
    }

    impl Beeper for FakeBuzzer {
        type Error = Call;

        fn set(&mut self, on: bool) -> Result<(), Self::Error> {
            self.record(if on { Call::On } else { Call::Off })
        }
    }

    impl Tunable for FakeBuzzer {
        fn set_tone(&mut self, hertz: u32) -> Result<(), Self::Error> {
            self.record(Call::SetTone(hertz))
        }

        fn reset_tone(&mut self) -> Result<(), Self::Error> {
            self.record(Call::ResetTone)
        }
    }

    /// Plays `notes`, and returns the result with every wait.
    fn play_recorded(buzzer: &mut FakeBuzzer, notes: &[Note]) -> (Result<(), Call>, Vec<u32>) {
        let mut waits = Vec::new();
        let result = play(buzzer, notes, |ms| waits.push(ms));
        (result, waits)
    }

    #[test]
    fn play_sounds_each_note_and_restores_the_tone() {
        let mut buzzer = FakeBuzzer::default();
        let (result, waits) =
            play_recorded(&mut buzzer, &[tone(1000, 20), rest(10), tone(2000, 30)]);
        assert_eq!(result, Ok(()));
        assert_eq!(waits, [20, 10, 30]);
        assert_eq!(
            buzzer.calls,
            [
                Call::SetTone(1000),
                Call::On,
                Call::Off,
                Call::SetTone(2000),
                Call::On,
                Call::Off,
                Call::ResetTone,
            ]
        );
    }

    #[test]
    fn play_silences_and_restores_after_an_error() {
        for broken in [Call::SetTone(1000), Call::On] {
            let mut buzzer = FakeBuzzer::breaking(&[broken]);
            let (result, waits) = play_recorded(&mut buzzer, &[tone(1000, 20), tone(2000, 30)]);
            assert_eq!(result, Err(broken));
            assert_eq!(waits, [0_u32; 0], "{broken:?}");
            assert!(
                buzzer
                    .calls
                    .ends_with(&[broken, Call::Off, Call::ResetTone]),
                "{broken:?}"
            );
        }
    }

    #[test]
    fn play_stops_at_a_rest_that_fails() {
        let mut buzzer = FakeBuzzer::breaking(&[Call::Off]);
        let (result, waits) = play_recorded(&mut buzzer, &[rest(10), tone(1000, 20)]);
        assert_eq!(result, Err(Call::Off));
        assert_eq!(waits, [0_u32; 0]);
        // The rest that fails, then the cleanup.
        assert_eq!(buzzer.calls, [Call::Off, Call::Off, Call::ResetTone]);
    }

    #[test]
    fn play_returns_the_first_error() {
        let mut buzzer = FakeBuzzer::breaking(&[Call::On, Call::Off, Call::ResetTone]);
        let (result, _) = play_recorded(&mut buzzer, &[tone(1000, 20)]);
        assert_eq!(result, Err(Call::On));
    }

    #[test]
    fn play_restores_the_tone_when_silencing_fails() {
        let mut buzzer = FakeBuzzer::breaking(&[Call::Off]);
        let (result, _) = play_recorded(&mut buzzer, &[tone(1000, 20)]);
        assert_eq!(result, Err(Call::Off));
        assert_eq!(buzzer.calls.last(), Some(&Call::ResetTone));
    }

    #[test]
    fn play_reports_a_tone_it_could_not_restore() {
        let mut buzzer = FakeBuzzer::breaking(&[Call::ResetTone]);
        let (result, _) = play_recorded(&mut buzzer, &[tone(1000, 20)]);
        assert_eq!(result, Err(Call::ResetTone));
    }

    #[test]
    fn play_of_no_notes_leaves_the_buzzer_off() {
        let mut buzzer = FakeBuzzer::default();
        let (result, waits) = play_recorded(&mut buzzer, &[]);
        assert_eq!(result, Ok(()));
        assert_eq!(waits, [0_u32; 0]);
        assert_eq!(buzzer.calls, [Call::Off, Call::ResetTone]);
    }

    #[test]
    fn one_up_lasts_910_ms() {
        let total: u32 = ONE_UP.iter().map(|note| note.millis()).sum();
        assert_eq!(total, 910);
    }

    #[test]
    fn one_up_lengths_are_whole_ticks() {
        for note in ONE_UP {
            let millis = note.millis();
            assert!(millis > 0 && millis.is_multiple_of(10), "{note:?}");
        }
    }

    #[test]
    fn one_up_tones_are_audible() {
        for note in ONE_UP {
            if let Note::Tone { hertz, .. } = note {
                assert!((100..=20_000).contains(&hertz), "{note:?}");
            }
        }
    }
}

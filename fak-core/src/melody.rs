//! Short melodies for a buzzer that can change its tone.
//!
//! The melodies are in a module per source, like [`kirby`].
//! [`play`] drives a [`Tunable`] buzzer through a list of [`Note`]s.
//! Like [`morse::play`](crate::morse::play), it takes the wait as a parameter, so the tests run it on the PC with a fake buzzer.

use crate::morse::Beeper;

pub mod kirby;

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
///
/// A bad note would only cut the melody on the device, with a line in the log.
/// So it panics here instead, which fails the build of a melody in a `const`.
const fn tone(hertz: u32, millis: u32) -> Note {
    assert!(
        100 <= hertz && hertz <= 20_000,
        "a tone must be 100 to 20000 Hz"
    );
    assert!(millis > 0, "a note must last more than 0 ms");
    Note::Tone { hertz, millis }
}

/// Builds a [`Note::Rest`].
const fn rest(millis: u32) -> Note {
    assert!(millis > 0, "a rest must last more than 0 ms");
    Note::Rest { millis }
}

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
/// For each note it awaits `wait` with the note's length in milliseconds.
///
/// Dropping the future in the middle of a melody also switches the buzzer off and restores the tone.
/// That happens when another task ends: the fault code then sounds on the same buzzer, and needs its own tone.
///
/// # Errors
///
/// Returns the first error of the buzzer, and plays no more notes after it.
/// Even then it tries both to switch the buzzer off and to restore the tone.
pub async fn play<B: Tunable>(
    buzzer: &mut B,
    notes: &[Note],
    wait: impl AsyncFnMut(u32),
) -> Result<(), B::Error> {
    let mut playing = Playing {
        buzzer,
        stopped: false,
    };
    let played = play_notes(playing.buzzer, notes, wait).await;
    played.and(playing.stop())
}

/// A buzzer in the middle of a melody. Dropping it stops the sound, unless [`stop`](Self::stop) already did.
struct Playing<'b, B: Tunable> {
    buzzer: &'b mut B,
    stopped: bool,
}

impl<B: Tunable> Playing<'_, B> {
    /// Switches the buzzer off and restores its own tone.
    /// It tries both, so an error doesn't leave the tone on or changed, and returns the first error.
    fn stop(&mut self) -> Result<(), B::Error> {
        self.stopped = true;
        let silenced = self.buzzer.set(false);
        let restored = self.buzzer.reset_tone();
        silenced.and(restored)
    }
}

impl<B: Tunable> Drop for Playing<'_, B> {
    fn drop(&mut self) {
        if !self.stopped {
            // Nobody is left to receive the error.
            drop(self.stop());
        }
    }
}

/// The notes of [`play`], without the cleanup. It stops at the first error.
async fn play_notes<B: Tunable>(
    buzzer: &mut B,
    notes: &[Note],
    mut wait: impl AsyncFnMut(u32),
) -> Result<(), B::Error> {
    for note in notes {
        match *note {
            Note::Tone { hertz, .. } => {
                buzzer.set_tone(hertz)?;
                buzzer.set(true)?;
            }
            Note::Rest { .. } => buzzer.set(false)?,
        }
        wait(note.millis()).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{
        pin::pin,
        task::{Context, Poll, Waker},
    };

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
        let result = {
            // No wait is pending here, so the first poll plays the whole melody.
            let playing = pin!(play(buzzer, notes, async |ms| waits.push(ms)));
            match playing.poll(&mut Context::from_waker(Waker::noop())) {
                Poll::Ready(result) => result,
                Poll::Pending => panic!("the melody didn't end"),
            }
        };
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
    fn a_melody_dropped_in_the_middle_silences_and_restores() {
        let mut buzzer = FakeBuzzer::default();
        {
            let notes = [tone(1000, 20), tone(2000, 30)];
            let playing = pin!(play(&mut buzzer, &notes, async |_| std::future::pending().await));
            let poll = playing.poll(&mut Context::from_waker(Waker::noop()));
            assert_eq!(poll, Poll::Pending);
        }
        assert_eq!(
            buzzer.calls,
            [Call::SetTone(1000), Call::On, Call::Off, Call::ResetTone]
        );
    }

    #[test]
    fn play_of_no_notes_leaves_the_buzzer_off() {
        let mut buzzer = FakeBuzzer::default();
        let (result, waits) = play_recorded(&mut buzzer, &[]);
        assert_eq!(result, Ok(()));
        assert_eq!(waits, [0_u32; 0]);
        assert_eq!(buzzer.calls, [Call::Off, Call::ResetTone]);
    }
}

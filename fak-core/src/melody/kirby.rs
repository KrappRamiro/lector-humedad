//! Sounds of Kirby Super Star, as single notes.
//!
//! Every length is a multiple of 10 ms, because the device waits in ticks of 10 ms.

use super::{Note, rest, tone};

/// The "1-up" jingle.
///
/// The notes come from `062-1up.wav` in <https://sounds.spriters-resource.com/snes/kirbysuperstar/asset/412899/>.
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

/// The "pause" sound, from `065-pause.wav`: four rising notes.
pub const PAUSE: [Note; 4] = [
    tone(1319, 40), // E6
    tone(1397, 50), // F6
    tone(1568, 50), // G6
    tone(2093, 80), // C7
];

/// The sound of a new helper, from `067-helper.wav`: a long trill, then a rising chord.
/// The file has several voices at once, so this keeps the one that stands out at each moment.
pub const HELPER: [Note; 53] = [
    tone(1319, 40), // E6
    tone(1568, 30), // G6
    tone(1976, 40), // B6
    tone(2637, 20), // E7
    tone(1175, 30), // D6
    tone(1976, 20), // B6
    tone(1047, 20), // C6
    tone(1397, 30), // F6
    tone(1760, 30), // A6
    tone(2093, 40), // C7
    tone(2794, 30), // F7
    tone(1397, 20), // F6
    tone(2093, 20), // C7
    tone(1319, 20), // E6
    tone(1976, 30), // B6
    tone(1397, 20), // F6
    tone(2093, 20), // C7
    tone(1760, 20), // A6
    tone(2794, 20), // F7
    tone(2349, 10), // D7
    tone(3136, 30), // G7
    tone(1397, 10), // F6
    tone(1760, 10), // A6
    tone(1976, 20), // B6
    tone(1760, 10), // A6
    tone(1397, 10), // F6
    tone(2349, 20), // D7
    tone(1976, 10), // B6
    tone(1760, 10), // A6
    tone(2794, 20), // F7
    tone(2349, 10), // D7
    tone(1397, 10), // F6
    tone(3136, 20), // G7
    tone(1397, 10), // F6
    tone(1760, 10), // A6
    tone(1976, 20), // B6
    tone(1760, 10), // A6
    tone(1397, 10), // F6
    tone(2349, 20), // D7
    tone(1976, 10), // B6
    tone(1760, 10), // A6
    tone(2794, 20), // F7
    tone(2349, 10), // D7
    tone(1397, 10), // F6
    tone(3136, 20), // G7
    tone(1397, 10), // F6
    tone(1976, 20), // B6
    tone(1047, 70), // C6
    tone(1319, 40), // E6
    tone(1568, 90), // G6
    tone(2093, 20), // C7
    tone(2637, 70), // E7
    tone(3136, 20), // G7
];

/// The sound of copying an ability, from `068-copyability.wav`.
///
/// The file goes down to E5, where this board's buzzer sounds mostly harmonics.
/// So the notes are one or two octaves higher, with a D7 in place of a G5 to keep the fall smooth, and the low voice that slides is left out.
pub const COPY_ABILITY: [Note; 14] = [
    tone(4699, 50), // D8
    tone(4186, 40), // C8
    tone(3729, 50), // A#7
    tone(3136, 40), // G7
    tone(2637, 50), // E7
    tone(2349, 40), // D7
    tone(2093, 50), // C7
    tone(2637, 50), // E7
    tone(3136, 40), // G7
    tone(3729, 50), // A#7
    tone(4186, 40), // C8
    tone(3136, 30), // G7
    tone(4186, 20), // C8
    tone(5274, 90), // E8
];

/// The sound of entering a door, from `077-door.wav`: a falling zigzag.
pub const DOOR: [Note; 11] = [
    tone(2637, 30), // E7
    tone(2217, 30), // C#7
    tone(2349, 30), // D7
    tone(1976, 30), // B6
    tone(2093, 30), // C7
    tone(1760, 30), // A6
    tone(1865, 30), // A#6
    tone(1568, 30), // G6
    tone(1661, 30), // G#6
    tone(1397, 30), // F6
    tone(1480, 40), // F#6
];

/// The sound of finding a treasure, from `134-gettreasure.wav`.
/// It keeps only the high bells, without the chords below them.
pub const GET_TREASURE: [Note; 13] = [
    tone(1480, 80),  // F#6
    tone(1865, 80),  // A#6
    tone(2217, 90),  // C#7
    tone(1661, 80),  // G#6
    tone(2093, 80),  // C7
    tone(2489, 90),  // D#7
    tone(1865, 150), // A#6
    tone(2794, 100), // F7
    tone(1397, 90),  // F6
    tone(1568, 90),  // G6
    tone(1760, 90),  // A6
    tone(2637, 80),  // E7
    tone(3520, 120), // A7
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every melody, with its length in milliseconds. A new one goes here too.
    const MELODIES: [(&str, &[Note], u32); 6] = [
        ("ONE_UP", &ONE_UP, 910),
        ("PAUSE", &PAUSE, 220),
        ("HELPER", &HELPER, 1200),
        ("COPY_ABILITY", &COPY_ABILITY, 640),
        ("DOOR", &DOOR, 340),
        ("GET_TREASURE", &GET_TREASURE, 1220),
    ];

    #[test]
    fn melodies_last_as_long_as_their_source() {
        for (name, notes, expected_ms) in MELODIES {
            let total: u32 = notes.iter().map(|note| note.millis()).sum();
            assert_eq!(total, expected_ms, "{name}");
        }
    }

    #[test]
    fn melody_lengths_are_whole_ticks() {
        for (name, notes, _) in MELODIES {
            for note in notes {
                let millis = note.millis();
                assert!(millis > 0 && millis.is_multiple_of(10), "{name}: {note:?}");
            }
        }
    }

    #[test]
    fn melody_tones_are_audible() {
        for (name, notes, _) in MELODIES {
            for note in notes {
                if let Note::Tone { hertz, .. } = note {
                    assert!((100..=20_000).contains(hertz), "{name}: {note:?}");
                }
            }
        }
    }
}

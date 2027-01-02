"""Checks a melody for this buzzer and prints it as a Rust constant.

melody.py NAME "E7 30 C#7 30 - 70 ..." [--source in.wav] [--transpose 12] [--preview out.wav]
Each note is a name with sharps (A#6, not Bb6) and a length in ms. A dash is a rest.
The source check uses the notes as written. The rest uses them after the transposition.
"""
import argparse
import struct
import sys
import wave

import numpy as np

# Hertz. Below LOW the harmonics cover the note, and below TOO_LOW it sounded bad to the user.
# From CLEAR up the note itself is the loudest. See SKILL.md and response.md.
TOO_LOW, LOW, CLEAR, HIGH = 1300, 1900, 2600, 5300
NAMES = "C C# D D# E F F# G G# A A# B".split()

parser = argparse.ArgumentParser()
parser.add_argument("name")
parser.add_argument("notes")
parser.add_argument("--source")
parser.add_argument("--preview")
parser.add_argument("--transpose", type=int, default=0, help="semitones")
args = parser.parse_args()

words = args.notes.split()
if len(words) % 2:
    sys.exit("each note needs a length")
melody = []
for name, millis in zip(words[::2], map(int, words[1::2])):
    if millis <= 0 or millis % 10:
        sys.exit(f"{name} {millis}: a length must be a multiple of 10 ms, the step of tracks.py")
    if name == "-":
        melody.append((name, 0, 0, millis))
        continue
    if name[:-1] not in NAMES or not name[-1].isdigit():
        sys.exit(f"{name}: not a note. Write it like A#6, with sharps")
    midi = NAMES.index(name[:-1]) + 12 * (int(name[-1]) + 1)
    written, hertz = (round(440 * 2 ** ((m - 69) / 12)) for m in (midi, midi + args.transpose))
    midi += args.transpose
    melody.append((f"{NAMES[midi % 12]}{midi // 12 - 1}", hertz, written, millis))

source = None
if args.source:
    with wave.open(args.source) as file:
        rate = file.getframerate()
        source = np.frombuffer(file.readframes(file.getnframes()), "<i2").reshape(-1, file.getnchannels()).mean(axis=1)
    window = int(0.032 * rate)
    source = np.concatenate([np.zeros(window // 2), source, np.zeros(window)])
    freqs = np.fft.rfftfreq(16384, 1 / rate)

at = 0
low_ms = 0
missing = 0
for name, hertz, written, millis in melody:
    remarks = []
    if hertz:
        if hertz < TOO_LOW:
            remarks.append("TOO LOW" if millis > 90 else "TOO LOW, unless it is in a fast run")
        elif hertz < LOW:
            remarks.append("weak, and long: move it up" if millis > 150 else "weak" if millis > 90 else "weak, but short enough")
        elif hertz < CLEAR:
            remarks.append("octave above is louder")
        elif hertz > HIGH:
            remarks.append("shrill")
        if hertz < LOW:
            low_ms += millis
        if source is not None:
            best = 0
            for center in range(at + 5, at + millis, 10):
                chunk = source[int(center / 1000 * rate) :][:window]
                if len(chunk) < window:
                    break
                level = np.abs(np.fft.rfft(chunk * np.hanning(window), 16384))
                near = (freqs > written * 0.975) & (freqs < written * 1.025)
                best = max(best, level[near].max() / (level[freqs > 80].max() + 1e-9))
            if best < 0.3:
                missing += 1
                remarks.append(f"NOT IN THE SOURCE at this time ({best:.2f} of the loudest)")
    print(f"{at:5d} ms  {name:4s} {hertz:5d} Hz {millis:4d} ms  {'; '.join(remarks)}")
    at += millis
sounding = sum(millis for _, hertz, _, millis in melody if hertz)
print(f"\ntotal {at} ms, {100 * low_ms // max(sounding, 1)} % of the sound is below {LOW} Hz")
if source is not None:
    print(f"source: {missing} notes missing" if missing else "source: every note is in the file at its time")
print()

print(f"pub const {args.name}: [Note; {len(melody)}] = [")
for name, hertz, _, millis in melody:
    print(f"    tone({hertz}, {millis}), // {name}" if hertz else f"    rest({millis}),")
print("];")

if args.preview:
    samples, phase = [], 0.0
    for _, hertz, _, millis in melody:
        for _ in range(44100 * millis // 1000):
            phase += hertz / 44100
            samples.append(0 if not hertz else 5000 if phase % 1 < 0.5 else -5000)
    with wave.open(args.preview, "wb") as file:
        file.setnchannels(1)
        file.setsampwidth(2)
        file.setframerate(44100)
        file.writeframes(struct.pack(f"<{len(samples)}h", *samples))

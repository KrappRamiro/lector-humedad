"""Measures the buzzer from a recording of sweep.rs: response.py <recording.wav>

For each tone, the level in dB of the note, of its 2nd and 3rd harmonics, and of the noise. The note is clear when it is the highest.
"""
import sys
import wave

import numpy as np

NAMES = "C C# D D# E F F# G G# A A# B".split()
with wave.open(sys.argv[1]) as file:
    rate = file.getframerate()
    audio = np.frombuffer(file.readframes(file.getnframes()), "<i2") / 32768
audio = audio - audio.mean()


def level(start_s, end_s, hertz):
    chunk = audio[int(start_s * rate) : int(end_s * rate)]
    spectrum = np.abs(np.fft.rfft(chunk * np.hanning(len(chunk)), 65536)) / len(chunk)
    freqs = np.fft.rfftfreq(65536, 1 / rate)
    near = (freqs > hertz * 0.985) & (freqs < hertz * 1.015)
    return 20 * np.log10(spectrum[near].max() + 1e-9)


# The marker is the 350 ms stretch where 2048 Hz never drops.
marker = [level(at, at + 0.05, 2048) for at in np.arange(0, len(audio) / rate - 0.5, 0.01)]
begin = max(range(len(marker) - 36), key=lambda i: min(marker[i : i + 35]))
marker_s = begin / 100
print(f"marker at {marker_s:.2f} s, {np.median(marker[begin : begin + 35]):.0f} dB. It should start about 2.5 s after the boot.")
print("| Note | Hz | Note dB | 2nd | 3rd | Noise |\n|---|---|---|---|---|---|")
start = marker_s + 0.46
for semitone in range(40):
    hertz = int(659.26 * 2 ** (semitone / 12))
    midi = 76 + semitone
    parts = [level(start + 0.03, start + 0.11, hertz * k) for k in (1, 2, 3)]
    noise = level(marker_s - 0.5, marker_s - 0.42, hertz)
    print(f"| {NAMES[midi % 12]}{midi // 12 - 1} | {hertz} | " + " | ".join(f"{v:.0f}" for v in [*parts, noise]) + " |")
    start += 0.18

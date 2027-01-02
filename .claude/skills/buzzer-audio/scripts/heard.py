"""Prints the buzzer notes heard in a recording: heard.py <recording.wav>

The level is how far the note stands over the noise. Voices in the room also show up, usually below 1900 Hz.
"""
import sys
import wave

import numpy as np

NAMES = "C C# D D# E F F# G G# A A# B".split()
LOWEST, HIGHEST, MIN_LEVEL = 1000, 5600, 15

with wave.open(sys.argv[1]) as file:
    rate = file.getframerate()
    audio = np.frombuffer(file.readframes(file.getnframes()), "<i2") / 32768
window, hop = int(0.03 * rate), int(0.01 * rate)
freqs = np.fft.rfftfreq(8192, 1 / rate)
band = (freqs > LOWEST) & (freqs < HIGHEST)
last = None
for start in range(0, len(audio) - window, hop):
    level = np.abs(np.fft.rfft(audio[start : start + window] * np.hanning(window), 8192))
    peak = np.argmax(level * band)
    # A muted microphone records zeros, which have no peak and no noise.
    over_noise = level[peak] / max(np.median(level[band]), 1e-9)
    if over_noise < MIN_LEVEL:
        last = None
        continue
    midi = round(69 + 12 * np.log2(freqs[peak] / 440))
    name = f"{NAMES[midi % 12]}{midi // 12 - 1}"
    if name != last:
        print(f"{(start + window / 2) / rate:6.2f} s  {name:4s} {freqs[peak]:5.0f} Hz  level {over_noise:.0f}")
        last = name

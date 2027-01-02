"""Prints the strongest notes of a WAV file every 10 ms: tracks.py <file.wav>

Each line: start time, length in ms, loudness, then up to 4 notes with their level relative to the loudest one.
Lines with the same notes are joined.
"""
import sys
import wave

import numpy as np

NAMES = "C C# D D# E F F# G G# A A# B".split()
HOP_S, WINDOW_S, FFT = 0.01, 0.032, 16384


def note(hertz):
    midi = round(69 + 12 * np.log2(hertz / 440))
    return f"{NAMES[midi % 12]}{midi // 12 - 1}"


with wave.open(sys.argv[1]) as file:
    if file.getsampwidth() != 2:
        sys.exit("needs 16-bit samples: ffmpeg -i in.wav -c:a pcm_s16le out.wav")
    rate = file.getframerate()
    audio = np.frombuffer(file.readframes(file.getnframes()), "<i2").reshape(-1, file.getnchannels())
audio = audio.mean(axis=1) / 32768
window = int(WINDOW_S * rate)
freqs = np.fft.rfftfreq(FFT, 1 / rate)
# Padding centers each window on its time.
padded = np.concatenate([np.zeros(window // 2), audio, np.zeros(window)])

groups = []
for start in range(0, len(audio), int(HOP_S * rate)):
    chunk = padded[start : start + window]
    loudness = np.sqrt((chunk**2).mean())
    found = []
    if loudness >= 0.004:
        level = np.abs(np.fft.rfft(chunk * np.hanning(window), FFT))
        level[freqs < 80] = 0
        peaks = np.flatnonzero((level[1:-1] > level[:-2]) & (level[1:-1] >= level[2:]) & (level[1:-1] > 0.3 * level.max())) + 1
        for peak in sorted(peaks, key=lambda p: -level[p]):
            name = note(freqs[peak])
            if name not in [other for other, _ in found]:
                found.append((name, level[peak] / level.max()))
        found = found[:4]
    key = sorted(name for name, _ in found)
    if groups and groups[-1][0] == key:
        groups[-1][2] += 10
    else:
        groups.append([key, start / rate, 10, loudness, found])

print(f"{len(audio) / rate:.2f} s, {rate} Hz")
for _, start_s, millis, loudness, found in groups:
    text = " ".join(f"{name}({level:.1f})" for name, level in found) or "silence"
    print(f"{start_s:6.2f} s {millis:5d} ms  {loudness:.2f}  {text}")

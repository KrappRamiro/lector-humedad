#!/usr/bin/env bash
# board.sh build <snippet.rs> <out.elf>      main.rs with the snippet after the buzzer setup. Restores main.rs.
# board.sh hear <file.elf> <seconds> <out.wav>   flashes, records the microphone, saves the serial log in <out>.log.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

build() {
  git diff --quiet HEAD -- src/main.rs || { echo "src/main.rs has changes: commit them first"; exit 1; }
  trap 'git checkout -q -- src/main.rs' EXIT
  python3 - "$1" <<'P'
import sys
path = "src/main.rs"
text = open(path).read()
anchor = "    let mut buzzer = buzzer.unwrap_or_else(|e| restart::fail_early(e));\n"
assert text.count(anchor) == 1, "the buzzer setup line changed: update the anchor in board.sh"
open(path, "w").write(text.replace(anchor, anchor + open(sys.argv[1]).read()))
P
  if ! devenv shell -- cargo build --release >"$2.build.log" 2>&1; then
    grep -A8 "^error" "$2.build.log"
    exit 1
  fi
  cp target/riscv32imc-esp-espidf/release/lector-humedad "$2"
  echo "built $2"
}

# Global, not `local`: the EXIT trap runs after `hear` returns, when its locals are gone.
reader=""
recorder=""
muted=no

# Mutes the microphone again first, so nothing that fails later can leave it on.
stop_hearing() {
  if [ "$muted" = yes ]; then wpctl set-mute @DEFAULT_AUDIO_SOURCE@ 1; fi
  if [ -n "$recorder" ]; then kill -INT "$recorder" 2>/dev/null || true; fi
  if [ -n "$reader" ]; then kill "$reader" 2>/dev/null || true; fi
}

hear() {
  local port
  port=$(command ls /dev/ttyACM* | head -1)
  devenv shell -- espflash flash -p "$port" "$1" 2>&1 | tail -1
  case "$(wpctl get-volume @DEFAULT_AUDIO_SOURCE@)" in *MUTED*) muted=yes ;; esac
  trap stop_hearing EXIT
  trap 'exit 130' INT TERM
  cat "$port" >"${3%.wav}.log" &
  reader=$!
  wpctl set-mute @DEFAULT_AUDIO_SOURCE@ 0
  pw-record --rate 44100 --channels 1 --format s16 "$3" &
  recorder=$!
  # `wait` lets a signal run the trap at once, and a foreground command wouldn't.
  sleep "$2" &
  wait $!
  kill -INT "$recorder"
  wait "$recorder" || true
  recorder=""
  echo "recorded $3, serial log in ${3%.wav}.log"
}

case "${1:-}" in
  build) build "$2" "$3" ;;
  hear) hear "$2" "$3" "$4" ;;
  *) sed -n 2,3p "$0"; exit 1 ;;
esac

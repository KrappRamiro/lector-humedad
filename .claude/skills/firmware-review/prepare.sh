#!/usr/bin/env bash
# Writes what the reviewers need: diff.patch, files.txt and paths.txt.
# Usage: prepare.sh <output folder> [base commit]
set -euo pipefail

out=$(realpath -m "${1:?output folder}")
base=${2:-origin/main}
cd "$(git rev-parse --show-toplevel)"
mkdir -p "$out"

code=(src fak-core fak-esp build.rs Cargo.toml clippy.toml sdkconfig.defaults .cargo)

# `git diff` leaves out files that git doesn't track yet, so they are added as new files.
git diff "$base" -- "${code[@]}" > "$out/diff.patch"
git ls-files --others --exclude-standard -- "${code[@]}" | while read -r file; do
    git diff --no-index -- /dev/null "$file" >> "$out/diff.patch" || true
done

{
    echo "# characters, lines before the tests, file, and CHANGED if the diff touches it"
    git ls-files --cached --others --exclude-standard -- "${code[@]}" | sort -u | while read -r file; do
        [ -f "$file" ] || continue
        lines=$(awk '/^#\[cfg\(test\)\]/ { exit } { n++ } END { print n + 0 }' "$file")
        changed=""
        if grep -qF "+++ b/$file" "$out/diff.patch"; then changed="CHANGED"; fi
        printf '%7d %5d %s %s\n' "$(wc -c < "$file")" "$lines" "$file" "$changed"
    done
} > "$out/files.txt"

# The version of a crate in Cargo.lock.
version() { awk -v name="\"$1\"" '$1 == "name" { found = ($3 == name) } $1 == "version" && found { gsub(/"/, "", $3); print $3; exit }' Cargo.lock; }
# Prints a name and a path, or MISSING.
show() { if [ -n "$2" ] && [ -e "$2" ]; then echo "$1: $2"; else echo "$1: MISSING"; fi; }

registry=$(find "${CARGO_HOME:-$HOME/.cargo}/registry/src" -mindepth 1 -maxdepth 1 -type d | head -1)
idf=$(awk -F'"' '/^ESP_IDF_VERSION/ { print $2 }' .cargo/config.toml)
# A changed option or feature leaves old build folders behind: the newest sdkconfig is the one in use.
sdkconfig=$(find target -path '*/release/build/esp-idf-sys*/out/sdkconfig' -printf '%T@ %p\n' 2>/dev/null | sort -rn | head -1 | cut -d' ' -f2- || true)
{
    echo "repo: $PWD"
    show "ESP-IDF $idf (docs in docs/en)" "$HOME/.espressif/esp-idf/$idf"
    for crate in esp-idf-svc esp-idf-hal esp-idf-sys embedded-svc embassy-sync embassy-time embassy-futures tm1637-embedded-hal serde_json; do
        show "$crate" "$registry/$crate-$(version "$crate")"
    done
    show "generated sdkconfig" "${sdkconfig:+$PWD/$sdkconfig}"
    show "esp-mqtt" "${sdkconfig:+$PWD/$(dirname "$sdkconfig")/managed_components/espressif__mqtt}"
    # The repo is next to fak-docs, or one folder deeper.
    show "MQTT contract" "$(find .. ../.. -maxdepth 5 -path '*fak-docs/docs/mqtt/organizacion-topicos.md' 2>/dev/null | head -1 | xargs -r realpath)"
} > "$out/paths.txt"

wc -l "$out"/diff.patch "$out"/files.txt
cat "$out/paths.txt"

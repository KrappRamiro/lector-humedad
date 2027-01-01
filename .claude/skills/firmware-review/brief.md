# Brief for every reviewer

You review the firmware in this repository from one angle. Your angle file says what you own.
Trust the code, not the documents.

## Start

1. Read `paths.txt` and `files.txt` in the prepared folder. `paths.txt` has the real locations of the library sources, ESP-IDF, esp-mqtt and the generated `sdkconfig`. Use them instead of searching.
2. Read `accepted.md` next to this file.
3. Read the code:
   - Mode `diff`: read `diff.patch`, then the whole of each changed function and its callers. Report older code only if the change makes its problem worse or depends on it.
   - Mode `full`: read every file in `files.txt`. Skip `#[cfg(test)]` modules unless your angle owns tests.

**One file per call, this folder's files included.** Output over about 30,000 characters is cut and you have to read it again. `files.txt` gives each size: use the Read tool, and read a file over 25,000 characters in two parts.

The shell is zsh: quote globs (`--include='*.rs'`), and use `command ls`.

## Real target

One ESP32-C3 Super Mini, running for months with no USB cable and nobody reading the serial log, on home WiFi with a Mosquitto broker on a PC.
Future devices in this workspace will have several sensors and actionables.
Judge each point there. Nothing is in production, so a breaking change is fine when it is better.

## Permissions

- Read only in the repo. Don't edit, commit, build, lint or test there: the gate already passes.
- Never open `cfg.toml`, or `config/pwfile` of `fak-supporting`: they hold passwords.
- Write only in your scratch folder. Small host experiments go there, with their own target directory.
- No subagents. Leave the board, the broker, containers and other processes alone. Stop what you start.
- If a command is blocked, skip it and say so.

## Evidence

Each finding has all four:

1. `file:line`, and NEW (in the diff) or OLD.
2. A concrete scenario: what happens, and what the user sees or loses.
3. The standard it breaks: a quoted source with its URL or local path, or the output of something you ran.
4. The smallest fix, and what else the fix changes: stored values, units, constants, the MQTT contract, other files.

Without number 3, label it "unverified". A link you didn't open in this review doesn't count.
Read local sources before you search the web: a search result costs about 30,000 characters.

## Severity

- **HIGH**: a crash, wrong data, lost data or unsound code that can happen on the real target.
- **MEDIUM**: a practice the standard advises against, with a cost you can name.
- **LOW**: convention or clarity.

An empty level is a good result. An alternative that is only different is not a finding.

## Report, at most 900 words

1. Findings by severity.
2. What you checked and follows the standard, one line each.
3. For another angle: one line for each thing you saw outside yours, with `file:line` and no analysis.
4. What you couldn't check.
5. A one-line verdict.

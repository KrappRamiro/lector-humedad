---
name: firmware-review
description: Use when a firmware feature is finished and about to reach main, after an ESP-IDF or esp-rs upgrade, when a new device crate is added, or when the user asks to check the code against Rust, embedded or ESP32 standards, antipatterns or bad practices. Not for a single lesson step (use /code-review) or for docs-only changes.
---

# Firmware review

Independent reviewers check the code against published standards, one angle each.
Their reports are claims: check each one before it reaches the user.

Invoking this skill is the user's permission to start the reviewers below. It covers no commit and no push.

## 1. Choose the scope

| Situation | Mode | Angles |
|---|---|---|
| A feature before `main` | `diff` | By the files that changed, see below |
| ESP-IDF or esp-rs upgrade | `full` | esp32, rust |
| New device crate, or the user asks for everything | `full` | rust, embedded, esp32 |

In `diff` mode, pick every row that matches:

| Changed | Angles |
|---|---|
| `fak-core/` only | rust. Add embedded if it touches sensor values, faults or stored formats |
| `fak-esp/`, `src/` | rust, embedded, esp32 |
| `sdkconfig.defaults`, `.cargo/config.toml`, partition table | esp32 |
| Only docs | None. Don't run this skill |

The gate must pass first (`devenv test --no-tui`). Reviewers don't look for what it catches.

## 2. Prepare

```bash
bash .claude/skills/firmware-review/prepare.sh <scratch>/review [base]
```

`base` is `origin/main` by default. The script writes `diff.patch`, `files.txt` and `paths.txt` in that folder.
Read `paths.txt`: a line that says `MISSING` needs a release build first, or reviewers waste calls searching for it.

Write your own suspicions in a private file. Never put them in a prompt.

## 3. Launch

One `general-purpose` agent per angle, all in the same message. The prompt is only this, with the paths filled in:

> Read `<repo>/.claude/skills/firmware-review/brief.md` first and follow it. Your angle is `<repo>/.claude/skills/firmware-review/<angle>.md`. Mode: `<diff|full>`. Prepared files: `<scratch>/review`. Your scratch folder: `<scratch>/review/<angle>`. Your final message is the report.

Don't edit the reviewed files while they work.

## 4. Check each finding

- Open the line and the source that the finding cites. Recompute its numbers.
- Agreement between two reviewers is not proof.
- Look for the consequence they missed: a changed unit, for example, also changes the constants written in the old unit.
- Drop what `accepted.md` covers.

## 5. Act

| Finding | What to do |
|---|---|
| Bug in the code under review | Fix it with a test, and show it before committing |
| Behaviour change in older code, or a refactor | Propose it. If the user accepts, it goes on its own `review/NN-name` branch |
| A lint, a test or `check-sdkconfig` could catch it | Add that check to the gate, so no reviewer has to find it again |
| The user rejects it | Add it to `accepted.md` with the reason |
| The user postpones it | Add it to "Known and pending" in `accepted.md` |

After a HIGH fix, send the new diff to one new reviewer of that angle.

Report to the user in Spanish: the verdict first, then what was fixed, what is proposed, what nobody could check, and anything said earlier that turned out wrong.

## 6. Improve the skill

```bash
python3 .claude/skills/firmware-review/audit.py <output file of each reviewer>
```

It lists each reviewer's calls that failed, were cut, or were repeated.
Fix the cause in `brief.md`, `prepare.sh` or the angle file in the same change. Two reviewers with the same finding means an unclear owner: fix the "Owns" lists.

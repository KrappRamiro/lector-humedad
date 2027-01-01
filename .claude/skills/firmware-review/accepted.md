# Don't report these

A concrete bug in how one of them is implemented is still a finding.

## Decisions of the user

| Decision | Reason |
|---|---|
| `std`, never `no_std` | The ESP-IDF services need it |
| `thiserror` in the libraries, `anyhow` only to carry the reason of a restart | One typed error per cause, with its code |
| `block_on` and `select_array` over boxed futures, not `embassy_executor` | Its tasks can't be generic over the ADC channel |
| `// --- //` separators, TODOs for future work, the `FIXTURE_` prefix | Style |
| `lector-humedad` is the root package | It stays there for now |

## Known and pending

| Gap | Where it stands |
|---|---|
| No access rules in the broker, no TLS | Later project |
| Readings taken offline are lost | Issue #17, designed |
| 2 MB flash setting on a 4 MB board, no OTA slots | Issue #17 reserves them |
| The readings queue holds 8, so a device with many gauges can drop some | Issue #17 replaces it |
| The sensor's dry voltage can be above the ADC's specified 2500 mV | Written in `CLAUDE.md`. Each unit is calibrated through its own ADC |
| Runtime faults are not shown on the display | Parked, section 11 of `docs/superpowers/specs/2026-12-11-fak-esp-design.md` |
| A hang is never restarted: `CONFIG_ESP_TASK_WDT_PANIC` is off and only the idle task is watched | Proposed to the user on 2027-01-01 |
| The reset reason is never published | Proposed on 2027-01-01 |
| One lost SNTP packet at boot restarts the device (30 s deadline, retry after 30 to 35 s) | Proposed on 2027-01-01 |
| A shorted or unplugged moisture sensor is published as a valid percentage | Proposed on 2027-01-01 |

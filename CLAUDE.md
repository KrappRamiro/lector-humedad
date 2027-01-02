# lector-humedad

An ESP32-C3 device that reads soil moisture, shows it on a 7-segment display
and publishes it over MQTT. This is a learning project: the user knows Rust
but is rusty, and is relearning embedded and ESP32 concepts.

## Layout

- `src/` holds only `main.rs` and `config.rs` (plus `build.rs` at the root).
  Reusable firmware code is in the `fak-esp` crate, and pure logic with host tests is in `fak-core`.
- `fak-esp` features: `tm1637` (display driver), `moisture` (sensor), `buzzer` (active or passive buzzer) and `diagnostics`.
  `diagnostics` is off by default and logs the free stack and heap: `cargo run --release --features diagnostics`.
  Put a new measurement for the developer in `fak_esp::diagnostics`, not in a temporary log line.
  Outside `fak_esp::boot`, the library never restarts the device and never takes a peripheral singleton.
  `boot` runs the shared boot steps for `main.rs` (`start`, `screen`, `nvs`, `network`); the buzzer and the display are built in `main.rs` and passed in.
  Elsewhere `main.rs` decides, with `restart::fail` (shows the code, sounds it in Morse, then restarts), `restart::fail_sounding` (buzzer up, display not yet) or `restart::fail_early` (before the buzzer is up).
  These take an error implementing `fak_core::fault::HasFault`, which every public `fak-esp` error does.
  Each has a `_with_code` form (`restart::fail_with_code`) that takes the code apart, for an error with no code of its own, such as an `EspError`, with an `anyhow::Error` and a context message as the reason.
  `fak-esp` uses anyhow only to carry the reason of a restart; public functions return typed `thiserror` errors, and only `tasks::TaskExit` converts into an `anyhow::Error`.
  A restart never comes sooner than 10 s after the failure. A device without a buzzer passes `fak_core::morse::NoBeeper`.
- Sounds of `main.rs`, all from `fak_core::melody::kirby`, each one every time its event happens, with no other condition:
  `PAUSE` once the display is up, `ONE_UP` right before the tasks start, `DOOR` when the WiFi link is lost, `HELPER` when it comes back, and `GET_TREASURE` when a calibration is saved.
  During the setup they use `sound::play_blocking`. While the tasks run, `SoundQueue::run` owns the buzzer and the others call `SoundQueue::play`, which returns at once.
  The library reports the event through a callback (`wifi::monitor`, `config_loop`), and `main.rs` chooses the sound.
- `fak_esp::adc::adc1` creates the ADC1 driver that analog sensors share.
- `fak_esp::tasks` runs the device's tasks: `main.rs` lists them with `tasks::forever(TaskFault::..., future)` and `tasks::until_error(wifi::monitor(...))`, and `tasks::run_until_exit` returns the `TaskExit` of the first one that ends.
  All of them run on one thread, in one `block_on`. Don't propose `embassy_executor`: its task functions can't be generic, so each sensor pin, which is its own type, would need a copy of the same task.
- Move decisions to `fak-core`, and leave the structs that hold state or hardware in `fak-esp`.
- A sensor stores its readings in a `fak_core::gauge::LatestGauge`; a new quantity is a new `Value` variant, not a new gauge type.
- The device ID never changes, so `fak_core::topics::Topics` owns it and builds every topic (`topics.availability()`, `reading(name)`, `command(actionable)`, `config_desired()`), and `parse_command(topic)` reads one back.
  `network::setup` builds it from the MAC and keeps it in `Network::topics`. Build topics through `Topics`; don't format `fak/v1/devices/...` strings by hand.
- Topics and payloads follow the contract in `../fak-docs/docs/mqtt/organizacion-topicos.md`. Change it there first.
- Actions arrive on `actionables/{actionable}/command`, and settings on `config/desired`.
  A device lists its switches in an `Actionables` built in a `const`, so an invalid one fails the build, and gives it to `network::Config::actionables`.
  `fak_esp::switch::switch_loop` runs their commands, publishes `state` and answers on `result`. The MQTT thread refuses an invalid command when it arrives.
  Retained `state` uses QoS 0 on purpose: esp-mqtt can send an old QoS 1 message after a newer one.
- `lector-humedad` has no actionables, so `examples/switch_bench.rs` tests that code on the same board, with the LED on GPIO8 as the switch.
  Flash it with `cargo run --release --example switch_bench`, and flash the real firmware afterwards.
  It leaves a retained `actionables/led/state` on the broker: clear it with an empty retained message.
- Every device runs `device_config::config_loop`, which answers each `config/desired` on `config/reported`, with a reason for each part it refuses.
  The rules are in `fak_core::device_config`, with host tests; `fak_esp::device_config` only saves (NVS namespace `fak_cal`) and publishes.
  A new setting follows that split, and its document must be parsed without recursion: a retained one that overflows the stack would restart the device on every boot.
- A sensor borrows its `CalibrationSlot`, from the `CalibrationSlots` of the device, which fails the build on a repeated name. The constant in `main.rs` is only the default of a device with nothing saved.
- Future devices go in this workspace, one binary crate each.
  `lector-humedad` stays the root package for now.
- The project uses `std` and won't move to `no_std`.
  Typed errors use `thiserror` with default features; don't hand-write `Display` and `Error` impls.
- Error codes: the table lives only in `fak-core/src/fault.rs`.
  A new failure that stops the device gets its own code in its area's free range.
  Each code also has a row in `docs/error-codes.md` (meaning, when, what to check); a host test fails if one is missing.
  Codes are two hex digits (`E-1B`), and each area takes whole blocks of 16.
  Reusable hardware and tasks belong in `fak-esp` or `fak-core` and get shared codes.
  `DeviceFault`, `E-F0` to `E-FF`, is only for logic that lives in one device's `main.rs`.
  Hardware takes `E-40` to `E-7F`, tasks `E-80` to `E-8F`, and `E-90` to `E-EF` is not yet defined.
  `E-00` is reserved for a future error.
- Log targets of moved modules start with `fak_esp::`. `fak_esp::logging::MODULES` lists every module except `fak_esp::moisture`, which the binary opts into through `DEBUG_TARGETS`.
  The binary's own targets are in `DEBUG_TARGETS` in `src/main.rs`.
  `boot::start` sets the levels right after installing the logger; a target it can't set only logs a warning.

## Which document decides

1. The user's message in this session.
2. The **Mentor** output style, `.claude/output-styles/mentor.md`: how to
   teach. It is the only place for teaching rules. Lessons show the complete
   code of each step and the user types it.
3. This file: project facts and work rules.
4. Plans and specs in `docs/superpowers/`: what to build and in which order.
   They don't contain teaching rules. If a plan or spec seems to contradict
   1 to 3, follow 1 to 3 and tell the user, so the plan gets fixed.

## Work rules

- Verify every ESP32 or Rust API claim before stating it. Use Context7
  (`/esp-rs/esp-idf-hal`, `/esp-rs/esp-idf-svc`) or, better, docs built from
  this project's locked versions: `cargo doc -p <crate> --no-deps --open`.
  Context7 can show a newer version than the one compiled here.
- Imports go through `esp_idf_svc::hal::...` and `esp_idf_svc::sys::...`.
  The project depends only on `esp-idf-svc`, which re-exports both.
- Read the `Default` of a driver's config struct before writing `..Default::default()`.
  It hid `Calibration::None` in the ADC, and the device published millivolts that were up to 11 % off.
- Use the `std-training` examples for idiomatic style. Adapt them, don't
  copy them.
- When the next step is clear and reversible (edit `cfg.toml`, build, flash,
  read the serial log, find the LAN IP), do it. Ask only before actions that
  need the user's `sudo` or that are destructive.
- The device runs unattended, with no USB cable and nobody reading the serial log.
  Judge every failure path (an `Err`, a panic, a C crash, the watchdog, a brownout) by how the user finds out without USB: a code on the display, an MQTT message, or state that survives the reboot (for example `ResetReason` read at boot).
  Logs help, but they are never the only channel.
- Call the board a "device", never a "station", in code, docs, lessons, specs and plans.
  The only exception is the WiFi term (STA mode, `WifiDeviceId::Sta`, station MAC).

## Configuration checks fail the build

The device runs unattended, without USB. A bad `cfg.toml` value that fails
only at runtime makes it restart in a loop in the field. So every rule a
`cfg.toml` value must follow is in `fak_core::cfg`, which has host tests, and
`build.rs` calls it. A build script can't have tests. Examples: not
empty, not the placeholder, SSID at most 32 bytes, WPA2 password 8 to 63
characters.

- Keep the runtime conversion (for example `try_into()` with
  `.context(...)`) when the types need it, as a safety net.
- A new `cfg.toml` key, or a new limit on an existing key, gets its rule and
  its test in `fak-core/src/cfg.rs` in the same change.
- Messages state the rule: "\`key\` can't ..." or "\`key\` must ...".
  `build.rs` adds the "cfg.toml: " prefix.

## Hardware

Board: ESP32-C3 Super Mini. Single-core RISC-V, target
`riscv32imc-esp-espidf`.

- ADC pins: GPIO0 to GPIO4 only (ADC1, channels 0 to 4).
- GPIO9 is the BOOT button. It can be a button input, but it is a strapping
  pin read at reset: no external circuit may pull it low.
- Strapping pins: GPIO2, GPIO8, GPIO9.
- GPIO8 and GPIO9 are silkscreened SDA and SCL. This project uses no I2C.
- SPI: MISO=GPIO5, MOSI=GPIO6, SS=GPIO7, SCK=GPIO4. UART: RX=GPIO20,
  TX=GPIO21.
- In use: GPIO0 (moisture sensor), GPIO5 and GPIO6 (TM1637 CLK and DIO),
  GPIO10 (buzzer).

## Components

1. **Capacitive Soil Moisture Sensor V2.0** (analog).
   - Wiring: VCC to 3.3V, GND to GND, AOUT to GPIO0. Its output stays in
     0 to 3.0 V with either 3.3 V or 5 V supply.
   - Rust: ADC oneshot API (`AdcDriver` and `AdcChannelDriver`), `DB_12`
     attenuation and the curve-fitting calibration, which uses the chip's factory values.
     Its accuracy is specified up to 2500 mV (ESP32-C3 datasheet, table 5-6).
     Above that it saturates at a voltage that depends on the chip: Espressif measured 2890 mV on one (https://developer.espressif.com/blog/2025/08/adc-performance/).
   - Calibrate each unit over MQTT: read `moisture-01-mv` dry and wet, then send `config/desired` (steps in the contract page).
     Never hardcode a moisture threshold.
   - Code: `fak-esp/src/moisture.rs`.
2. **TM1637 4-digit 7-segment display.** TM1637 uses its own 2-wire CLK/DIO
   protocol. It is not I2C: don't use the I2C driver.
   - Code: `fak-esp/src/display/tm1637.rs`.

3. **Buzzer**, on GPIO10. It sounds the fault code in Morse before a restart, and a melody for some events (see Layout).
   - `main.rs` builds the kind that is wired: `PassiveBuzzer` (this board)
     or `ActiveBuzzer`. The other line stays commented.
     An active buzzer can't change its tone, so it also needs every use of `sound` and `sounds` in `main.rs` removed.
   - Active buzzer (own oscillator, sounds with DC): GPIO10 to `+`, GND to
     `-`. The pin drives it high while it sounds.
   - Passive buzzer (needs a wave): LEDC sends a 2048 Hz square wave (`BUZZER_FREQUENCY_HZ` in `src/main.rs`, tune it to the buzzer).
     The one on this board is electromagnetic: its coil measures 42 ohms, so 3.3 V would push about 79 mA through it.
     It looks like the INGHAi GMC12085L100-42R2048 (5 V, 50 mA, 2048 Hz, https://www.lcsc.com/product-detail/C530345.html), but the exact model is not confirmed.
   - GPIO10 drives about 20 mA by default (ESP32-C3 datasheet, section 2.2), so an NPN transistor (2N2222) switches the buzzer:
     - The `5V` pin to 47 ohms, then the buzzer, then the collector. The emitter goes to GND.
     - GPIO10 to the base through 470 ohms, and 8.8 kilohms from the base to GND, which keeps the buzzer off during boot.
     - A 1N5819 in parallel with the buzzer, with its stripe (cathode) on the side of the 47 ohms. It absorbs the coil's voltage spike.
   - The `5V` pin comes from USB (measured 5.15 V), so the buzzer's current doesn't pass through the 3.3 V regulator.
   - Before wiring a passive buzzer straight to a pin, measure its resistance: tens of ohms means a coil, which needs the transistor.
   - For anything about sound (a new melody, a note that sounds bad, a WAV to turn into notes), use the `buzzer-audio` skill (`.claude/skills/buzzer-audio/`).
     It has the notes this buzzer plays well, measured, and the scripts to transcribe a sound and check it on the device.
   - Code: `fak-esp/src/buzzer.rs`, Morse in `fak-core/src/morse.rs`, the player in `fak-core/src/melody.rs`, its queue in `fak-esp/src/sound.rs` and the Kirby melodies in `fak-core/src/melody/kirby.rs`.

## Local MQTT broker

The broker is the Mosquitto service of `../fak-supporting`. Read broker facts there instead of asking.

- `mqtt_password` in `cfg.toml` equals the password given to
  `just mqtt-user`.
- `mqtt_host` is the LAN IP of the machine running the stack, on the WiFi
  network the device joins. Check it whenever `wifi_ssid` changes.

## Resources

- TM1637 example:
  https://github.com/JadKHaddad/tm1637/blob/main/examples/esp32/4-digits/src/bin/main.rs
- `std-training` (Espressif's embedded Rust training):
  `/home/krapp/dev/fak/std-training`. Useful:
  `advanced/i2c-sensor-reading/examples/part_1.rs`,
  `advanced/button-interrupt/`, `common/lib/rgb-led`.
- Espressif docs MCP (`search_espressif_sources`): datasheet, Technical
  Reference Manual, ESP-IDF guide. Use it for the C side and the hardware.
  - It covers only the newest ESP-IDF. If that is newer than
    `ESP_IDF_VERSION` in `.cargo/config.toml`, check answers against
    `~/.espressif/esp-idf/<version>`.
  - It doesn't cover the esp-rs crates or esp-mqtt. Use Context7 or
    `cargo doc` for the crates, and the component's source for esp-mqtt.
  - The esp-rs crates live in one repo, https://github.com/esp-rs/esp-idf. The old `esp-idf-sys`, `esp-idf-hal` and `esp-idf-svc` repos are archived.
  - Limit: 40 requests per hour, 200 per day. Search for the exact question.

## Traps and practices

### Build and manifests

- `cargo test` fails to link (`ldproxy`) even inside `fak-core/`, because `.cargo/config.toml` sets the ESP target for the whole workspace.
  Run host tests with `cargo test-core`, and host clippy with `--target x86_64-unknown-linux-gnu`.
- The pedantic clippy lints are on in the root `Cargo.toml`, and the gate fails on them.
  When one is wrong for a case, use `#[expect(clippy::name, reason = "...")]` on that item.
- After changing `ESP_IDF_VERSION`, the build reuses the same esp-idf-sys dir, and the bootloader CMake cache still points to the old ESP-IDF tree.
  Fix: `cargo clean -p esp-idf-sys`, and again with `--release` for the release profile.
- Editing `package.metadata.esp-idf-sys` doesn't rerun the ESP-IDF build,
  because no `esp-idf-sys` rerun rule tracks `Cargo.toml`. Fix:
  `touch sdkconfig.defaults`, rebuild debug and release, and check
  `*/out/main/idf_component.yml` (not `managed_components`).
- The `espressif/mqtt` metadata must be in exactly one manifest
  (`fak-esp/Cargo.toml`), and that crate must be a direct dependency of the
  root package.
- A library's `cargo::rustc-link-arg` doesn't reach the binary. Fix: the
  binary keeps `esp-idf-svc` as a direct dependency and its
  `embuild::espidf::sysenv::output()` call in `build.rs`.
- The gate is `enterTest` in `devenv.nix`, and CI runs that same script.
  Add a new check there, not as a "run X by hand" note here.
  It once skipped the `fak-esp` doctests and the docs, and a branch with two broken examples passed as good.
  Every `fak-esp` doctest must be `no_run`: a plain one fails to link (`Cannot locate argument '--ldproxy-linker <linker>'`), because rustdoc links it for the ESP target without the binary's linker setup.
- A doc link to a feature-gated module (`moisture`, `buzzer`) or to a private item warns only in some builds.
  A function named like a module in scope (`boot::network`) makes an ambiguous link that fails the doc build: write it as ``[`network`](fn@network)``.
  The gate builds the `fak-esp` docs with `--all-features` and with `--no-default-features` to catch both.
- `--all-features` hides a broken no-feature build of `fak-esp`. The gate
  runs `cargo hack clippy --each-feature` on `fak-esp`: no features, each one alone, and all.
- The gate compiles for the device only with `--release`, because another profile compiles ESP-IDF again.
  It still compiles ESP-IDF three times: Cargo rebuilds it when the features of a shared dependency (`syn`) change with the packages and features selected.
- ESP-IDF ignores an unknown or misspelled key in `sdkconfig.defaults`, and the build passes with the default value.
  `check-sdkconfig` (in the gate) compares each line with the generated `sdkconfig`.
- To see what takes space in the firmware, don't pass `-Wl,-Map` to the linker: ESP-IDF's own `-Map` flag wins, and no file appears at your path.
  The final link already overwrites `target/riscv32imc-esp-espidf/release/build/esp-idf-sys/<hash>/out/build/libespidf.map`: take the newest one, which names `lector_humedad`.
  Read it with `~/.espressif/python_env/idf6.1_*/bin/python3 -m esp_idf_size --archives <map>`.
  The size it gives `libesp_stdio.a` is really the text strings of all the C libraries, which the linker merges there.
- `.githooks/pre-push` runs the gate, and `enterShell` turns it on with `core.hooksPath`.
  It checks the working tree, uncommitted changes included. A cold run takes about 5 minutes, so push in the background from an agent.
- An old mtime on `target/*/build/esp-idf-sys/*/out/main/idf_component.yml`
  after a forced rerun (`touch sdkconfig.defaults`) is not a stale file:
  esp-idf-sys rewrites it only when its contents change and deletes it
  when no `extra_components` entry is found. Check the contents, not the
  date. Old `esp-idf-sys/<hash>` dirs also linger; the one whose `out/`
  has new files is the active one.
- The nightly is pinned by date in `devenv.nix` (`toolchainOf`), because `build-std` compiles std from the nightly's sources against the `libc` version std locks.
  A nightly can break the espidf std with no change here (`no field st_atime on type &libc::stat`, rust-lang/rust#164555).
  `devenv update` doesn't move the nightly: change the date and sha256 by hand, and only after the gate passes on the new one.
- espflash flashes its own default partition table (app takes the whole flash) unless it gets `--partition-table`, and esp-idf-sys says not to set `CONFIG_PARTITION_TABLE_CUSTOM*` in `sdkconfig.defaults` (its README, "custom partitions.csv").
  A custom table goes only in the espflash runner flag.
- The ESP-IDF Python environments in `~/.espressif/python_env` link to a Python in `/nix/store`, and Nix can't see that link.
  After `devenv update` moved Python, the weekly `nix-gc` deleted the old one, and the next ESP-IDF build failed with `No such file or directory: .../python_env/idf6.1_*/bin/python3`.
  ESP-IDF doesn't repair it, because `idf_tools.py` tests the link with `os.path.exists`, which is false for a broken link.
  `protect-esp-python` (run by `enterShell`) registers a garbage collection root inside each environment, and warns when one is already broken.
  Fix for a broken one: delete that folder and build.
- `devenv test` needs a `cfg.toml`, and the machine may have none: write the made-up one from `.github/workflows/rust_ci.yml`, run the gate, then delete it.

### Debugging on the device

- `main()` in `main.rs` sets up the buzzer, then the TM1637, right after
  taking the peripherals, so almost every failure shows its `E-` code
  (table in `fak-core/src/fault.rs`) and sounds it in Morse, three times.
  `E-40` to `E-42` (the display itself) only sound. `E-01` (taking the
  peripherals) and `E-50` to `E-52` (the buzzer) can only be logged, so a
  dark and silent board means one of those, or wiring or power.
  On the display, `b` and `d` stand for the hex digits B and D. For the cause, read the serial log:
  `espflash reset -p /dev/ttyACMn`, then `cat /dev/ttyACMn` with a
  `timeout`. The port number changes between sessions (`ttyACM0` or
  `ttyACM1`): check `/dev` first. Run the reset before starting `cat`:
  while `cat` holds the port, `espflash reset` hangs.
  Right after `espflash flash`, the first reset and `cat` can capture only the bootloader lines (about 500 bytes).
  Check the log size and run the reset and `cat` again.
- A disconnected TM1637 fails `init` with `Ack` (`E-42`), because the driver's `ack` feature is on and DIO is open-drain with a pull-up.
  This needs tm1637-embedded-hal 0.5.4 or newer: in 0.5.3 `ack` reads the driver's own low on DIO and never fails.
  To test a missing display without touching wires, pass a free GPIO (GPIO7) as DIO.
- `espflash flash` fails with `--no-stub` ("FlashEnd ... 0x1"). Flash
  without it.
- MQTT `select() timeout` while the broker answers on the PC means the PC
  firewall blocks port 1883 (NixOS `networking.firewall.allowedTCPPorts`).
- A board test that waits for an answer after a restart can take one the device sent just before it, and pass without proving anything.
  Wait for a new `online` on `meta/availability` first, and accept only messages with a later `ts`.
  After a flash, WiFi can fail several attempts and take over a minute: wait for a live `meta/metrics` before the first check.
- `espefuse summary` leaves the chip stopped in the bootloader, so the device goes silent with no error.
  Run `espflash reset -p /dev/ttyACMn` after it.
- When the board doesn't do what it should, find the error yourself. The user gave permission for this on 2027-01-01:
  record with the PC's microphone to hear the buzzer, run `cargo run`, and take over the serial port, closing the user's `espflash --monitor` if it holds it.
  Record only the test, and delete the recording afterwards.
  Compare what sounded with the serial log of the same boot: a fault code in Morse was once taken for the startup melody.
- A board on `/dev/ttyACM*` can still be in the middle of wiring.
  When the user said they would tell you, wait for their message before flashing or testing.
- `EspMqttEvent` doesn't expose the MQTT 5 properties of a message (`responseTopic`, `correlationData`).
  `fak_esp::mqtt` registers a second C event handler for them. Read them only from whole messages: esp-mqtt doesn't check them against its buffer in a message that arrives in parts.
- The device ID is the board's MAC and also its MQTT user name, and this repo is public.
  In docs, tests and pull requests write the made-up `a0b7653f1c22`, never an ID copied from a board's output.
- Don't pass the MQTT password with `-P`: any process list shows it.
  The mosquitto clients read options from `$XDG_CONFIG_HOME/mosquitto_pub` and `mosquitto_sub`.
- To test a failure with a broken `cfg.toml` value, keep the value inside
  the `fak_core::cfg` rules (SSID at most 32 bytes: prefix one character). A
  rejected value fails the build, and a flash right after it writes the
  previous binary, so the board shows a normal boot. Check that the build
  passed before flashing.
- A log line from the main task can reach the serial port many seconds after its timestamp (stdout buffering), while the MQTT thread's lines show at once.
  A short capture after a trigger (a `mosquitto_pub`) misses it: keep reading for a minute before calling it missing.
- Read at least 75 s of serial log for a setup failure test. The first
  WiFi association attempt often times out after 19 s, and SNTP and MQTT
  each wait 30 s, so a shorter window ends before the `E-` line.

### Working style

- A fact about a module or component (pull-ups on a board, a buzzer's resonance) needs a source, like the API claims in Work rules.
  Without one, leave it out of docs, comments and upstream issues; cite the data sheet with version, page and section.
- When a check finds something to fix in code or docs, fix it in the same session.
  Don't defer it to a later request; only replies posted to GitHub wait for the user.
- When a constraint in a request needs new support code (a "no anyhow in fak-esp" rule once led to a 200-line cause-chain printer to save 6 lines in `main.rs`), state the cost against the gain and ask before writing it.
- Build the simplest behavior the user asked for, without extra conditions on when it happens.
  The startup melody first played only at power-on, to keep restarts quiet, and it looked broken after every flash until the condition was removed.
- Removing an error code leaves a gap in its area, and the user wants none: move the later codes of that area down in the same change.
  The free space between areas, and between the display, ADC and buzzer ranges, is on purpose.
  Search for the variant names too, not only `E-XX`: the Morse tests expect the exact steps of some codes.
  Say in the commit message which codes changed meaning, because a device shows the old ones until it is flashed.
- When a change moves existing code, keep every error path: an `?` replaced
  by `if let Ok` drops the error silently. Compare each `?` before and after.
- After a squash merge, a branch that started from the merged branch shows false conflicts with `main` (nearly every file, many `add/add`).
  Move it with `git rebase --onto main <its old base> <branch>`, and preview with `git merge-tree --write-tree --merge-base=<its old base> main <branch>`.
- When a problem may come from the editor, read its config in
  `~/dev/krappvim` and verify the cause. Don't offer a guess.
- When switching WiFi networks in `cfg.toml`, comment out the previous
  network (`ssid`, password, `mqtt_host`) instead of deleting it.
- A design for shared code must hold for several gauges per device, of different kinds, and for future devices, not only for this board's one moisture sensor: check channel sizes, flash wear and capacity per gauge.
  The user had to point this out in the store-and-forward design.
- A datasheet PDF that a web fetch returns as binary can be read with `nix shell nixpkgs#poppler-utils -c pdftotext -layout`; cite its version, page and table.
- Teaching rules live only in the Mentor style. A plan header or a task
  section that repeats them drifts and contradicts it: keep plans to what to
  build.
- Mention a pending board test once, record it in the plan or the commit message, and move on.
  Don't repeat it or use it to push back on the next piece of work: the user runs it when they can.
- Review per stage.
  Design: an independent agent reviews the spec, each finding goes through `superpowers:receiving-code-review` (push back on wrong ones), then `superpowers:writing-plans`.
  Implementation, after each step the user writes: the gate (explain each pedantic lint it reports as a lesson), then `/code-review` on the diff.
  The user wants reviews to catch antipatterns, confusing names, logic and type errors, and non-idiomatic Rust.
  Before a feature reaches `main`, and after an ESP-IDF upgrade: the `firmware-review` skill (`.claude/skills/firmware-review/`), with one reviewer each for Rust, embedded practice and ESP32.
- A refactor found in a review is a proposal: put it on its own `review/NN-name` branch from `main`, never on the work branch.
  Some designs exist for planned work that the code doesn't show. Show the fix of a real bug before committing it.
- Use the `zero-hallucination-coder` skill for work in several files that touches ESP APIs, and `karpathy-coder` for a refactor that must keep the behavior.
- No loops with single-character variables such as `i` and `j`.
  Use iterators, or a clear name. In a `const fn`, where iterators don't work, take items off a slice: `while let [slot, later_slots @ ..] = remaining`.
- Reviews don't flag these deliberate choices (the skill's `accepted.md` has the design decisions):
  the `// --- //` separators (`src/main.rs`, `fak-core/src/readout.rs`);
  TODOs for future work (suggest `//` over `///` only, so rustdoc doesn't publish them);
  the `FIXTURE_` prefix for test data (not `TEST_`, which reads as a verb);
  and plan steps the user skips because they only prove something trivial (mark them "(skipped)" and don't insist).

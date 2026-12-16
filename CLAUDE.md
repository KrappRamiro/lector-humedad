# lector-humedad

An ESP32-C3 device that reads soil moisture, shows it on a 7-segment display
and publishes it over MQTT. This is a learning project: the user knows Rust
but is rusty, and is relearning embedded and ESP32 concepts.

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
- Use the `std-training` examples for idiomatic style. Adapt them, don't
  copy them.
- When the next step is clear and reversible (edit `cfg.toml`, build, flash,
  read the serial log, find the LAN IP), do it. Ask only before actions that
  need the user's `sudo` or that are destructive.

## Configuration checks belong in `build.rs`

The device runs unattended, without USB. A bad `cfg.toml` value that fails
only at runtime makes it restart in a loop in the field. So every rule a
`cfg.toml` value must follow is an `assert!` in `build.rs`. Examples: not
empty, not the placeholder, SSID at most 32 bytes, WPA2 password 8 to 63
characters.

- Keep the runtime conversion (for example `try_into()` with
  `.context(...)`) when the types need it, as a safety net.
- A new `cfg.toml` key, or a new limit on an existing key, gets its check in
  `build.rs` in the same change.
- Messages state the rule: "cfg.toml: \`key\` can't ..." or
  "cfg.toml: \`key\` must ...".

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

## Components

1. **Capacitive Soil Moisture Sensor V2.0** (analog).
   - Wiring: VCC to 3.3V, GND to GND, AOUT to GPIO0. Its output stays in
     0 to 3.0 V with either 3.3 V or 5 V supply.
   - Rust: ADC oneshot API (`AdcDriver` and `AdcChannelDriver`), `DB_12`
     attenuation (about 0 to 3.6 V).
   - Calibrate each unit by reading dry and wet values. Never hardcode a
     moisture threshold.
2. **TM1637 4-digit 7-segment display.** TM1637 uses its own 2-wire CLK/DIO
   protocol. It is not I2C: don't use the I2C driver.

## Local MQTT broker

The broker is the Mosquitto service of the `fak-supporting` stack,
`/home/krapp/dev/fak/fak-supporting`. Read broker facts there instead of
asking.

- Port and users: `docker-compose.yml` (1883, WebSocket 9001),
  `config/mosquitto.conf`, `README.md`. `just mqtt-user <device-id>` creates
  a user.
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
  - Limit: 40 requests per hour, 200 per day. Search for the exact question.

## Traps and practices

### Debugging on the device

- `run()` in `main.rs` starts the TM1637 before the network, so a setup
  failure shows its code: WiFi `E-10` to `E-21`, SNTP `E-30` to `E-32`,
  MQTT `E-40` to `E-42` (table in `fak-core/src/fault.rs`). A dark display means
  a failure before or during display init, or wiring or power. For the
  cause, read the serial log: `espflash reset -p /dev/ttyACMn`, then
  `cat /dev/ttyACMn` with a `timeout`. The port number changes between
  sessions (`ttyACM0` or `ttyACM1`): check `/dev` first. Run the reset
  before starting `cat`: while `cat` holds the port, `espflash reset`
  hangs.
- `espflash flash` fails with `--no-stub` ("FlashEnd ... 0x1"). Flash
  without it.
- MQTT `select() timeout` while the broker answers on the PC means the PC
  firewall blocks port 1883 (NixOS `networking.firewall.allowedTCPPorts`).
- An old mtime on `target/*/build/esp-idf-sys/*/out/main/idf_component.yml`
  after a forced rerun (`touch sdkconfig.defaults`) is not a stale file:
  esp-idf-sys rewrites it only when its contents change and deletes it
  when no `extra_components` entry is found. Check the contents, not the
  date. Old `esp-idf-sys/<hash>` dirs also linger; the one whose `out/`
  has new files is the active one.

- To test a failure with a broken `cfg.toml` value, keep the value inside
  the `build.rs` rules (SSID at most 32 bytes: prefix one character). A
  rejected value fails the build, and a flash right after it writes the
  previous binary, so the board shows a normal boot. Check that the build
  passed before flashing.
- Read at least 75 s of serial log for a setup failure test. The first
  WiFi association attempt often times out after 19 s, and SNTP and MQTT
  each wait 30 s, so a shorter window ends before the `E-NN` line.

### Working style

- When a change moves existing code, keep every error path: an `?` replaced
  by `if let Ok` drops the error silently. Compare each `?` before and after.
- When a problem may come from the editor, read its config in
  `~/dev/krappvim` and verify the cause. Don't offer a guess.
- When switching WiFi networks in `cfg.toml`, comment out the previous
  network (`ssid`, password, `mqtt_host`) instead of deleting it.
- Teaching rules live only in the Mentor style. A plan header or a task
  section that repeats them drifts and contradicts it: keep plans to what to
  build.

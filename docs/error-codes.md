# Error codes

A failure the device can't recover from stops it with an error code, `E-` and two hex digits, like `E-1B`.
The device shows the code on the display, sounds its two digits in Morse on the buzzer three times, logs it on the serial port, and restarts.
The restart comes at least 10 s after the failure.

Not every failure can use every channel:

- Before the buzzer is up, a failure is only logged: `E-01` and the buzzer's own codes, `E-50` to `E-52`.
- Before the display is up, a failure is logged and sounds, but doesn't show: the display's own codes, `E-40` to `E-42`.
- Every later failure shows, sounds and is logged.

On the display, the hex digits B and D are drawn as lowercase `b` and `d`.
The serial log line `restarting: failed with code E-NN: ...` gives the cause chain.
Read it with `espflash reset -p /dev/ttyACMn`, then `cat /dev/ttyACMn` (see "Debugging on the device" in `CLAUDE.md`).

`E-00` is reserved for a future error, and no failure uses it.
The code table itself lives in `fak-core/src/fault.rs`.
A host test checks that this file has one row for every code there.

## Boot errors, `E-01` to `E-0F`

| Code | What it means | When it happens | What to check |
|---|---|---|---|
| `E-01` | Taking the peripherals failed. Only logged. | First step of `main`. `Peripherals::take` fails only if something took them before. | A code change that takes the peripherals twice. |
| `E-02` | Taking the system event loop failed. | At boot, before WiFi. | A code change that takes the event loop twice, or the ESP-IDF error in the serial log. |
| `E-03` | Taking the default NVS partition failed. | At boot, before WiFi. A full partition, or one from a newer version, is erased and kept, so it doesn't cause this. | A code change that takes the partition twice, or a flash error in the serial log. |

## WiFi errors, `E-10` to `E-1F`

| Code | What it means | When it happens | What to check |
|---|---|---|---|
| `E-10` | Creating the WiFi driver failed. | At boot, first WiFi step. | The ESP-IDF error in the serial log. |
| `E-11` | Wrapping the WiFi driver failed. | At boot, right after `E-10`'s step. | The ESP-IDF error in the serial log. |
| `E-12` | The SSID is longer than 32 bytes. | At boot. `build.rs` rejects such a value first, so this is a safety net. | `wifi_ssid` in `cfg.toml`. |
| `E-13` | The WiFi password is longer than 64 bytes. | At boot. `build.rs` rejects such a value first, so this is a safety net. | `wifi_password` in `cfg.toml`. |
| `E-14` | The driver rejected the WiFi configuration. | At boot, when the SSID and password are applied. | `wifi_ssid` and `wifi_password` in `cfg.toml`, and the serial log. |
| `E-15` | The WiFi driver didn't start. | At boot, after the configuration. | The ESP-IDF error in the serial log. |
| `E-16` | The driver rejected the maximum transmit power. | At boot. `main.rs` checks at build time that the value is 8 to 84. | `WIFI_MAX_TX_POWER` in `src/main.rs`. |
| `E-17` | No association with the network after 5 attempts. | At boot, joining the network. | `wifi_ssid` and `wifi_password` in `cfg.toml`, that the network is a 2.4 GHz one in range, and `WIFI_MAX_TX_POWER` (some ESP32-C3 Super Mini boards connect only at low power). |
| `E-18` | Associated with the network, but got no IP address after 5 attempts. | At boot, after the association. | The router's DHCP server. |
| `E-19` | Reading the station IP address failed. | At boot, after getting an address. | The ESP-IDF error in the serial log. |
| `E-1A` | Reading the station MAC address failed. The device ID comes from it. | At boot, after WiFi is up. | The ESP-IDF error in the serial log. |
| `E-1B` | The WiFi link stayed down for 3 minutes. | While running. The device keeps reconnecting until then. | The router, and the signal where the device is. |

## SNTP errors, `E-20` to `E-2F`

| Code | What it means | When it happens | What to check |
|---|---|---|---|
| `E-20` | The SNTP client didn't start. | At boot, after WiFi. | `sntp_server` in `cfg.toml`, and the serial log. |
| `E-21` | The clock didn't sync within 30 s. | At boot, after WiFi. | That the WiFi network reaches the internet, `sntp_server` in `cfg.toml`, and that nothing blocks UDP port 123. |

## MQTT errors, `E-30` to `E-3F`

| Code | What it means | When it happens | What to check |
|---|---|---|---|
| `E-30` | The MQTT client (esp-mqtt) refused to start. | At boot, after SNTP. | `mqtt_host` and `mqtt_port` in `cfg.toml`, and the serial log. |
| `E-31` | Spawning the MQTT thread failed. | At boot, after the client starts. | The error in the serial log, usually memory. |
| `E-32` | The broker didn't accept the connection within 30 s. | At boot, after the client starts. | That the `fak-supporting` stack runs, that `mqtt_host` is the LAN IP of that machine on the device's network, that the machine's firewall lets port 1883 in, and that `mqtt_password` matches the one given to `just mqtt-user <device-id>`. |

## Hardware errors, `E-40` to `E-7F`

| Code | What it means | When it happens | What to check |
|---|---|---|---|
| `E-40` | The TM1637 CLK pin couldn't be set as an output. Sounds, doesn't show. | At boot, setting up the display. | The CLK pin in `src/main.rs` (GPIO5): a bug if another part uses it. |
| `E-41` | The TM1637 DIO pin couldn't be set as an open-drain input-output with a pull-up. Sounds, doesn't show. | At boot, setting up the display. | The DIO pin in `src/main.rs` (GPIO6): a bug if another part uses it. |
| `E-42` | The TM1637 driver's `init` failed. Sounds, doesn't show. | At boot, setting up the display. The serial log says `Ack` when no display answered on DIO. | With `Ack`: the display's wiring (CLK to GPIO5, DIO to GPIO6), its power and GND. Otherwise the pin error in the serial log. |
| `E-48` | Creating the ADC1 driver failed. | At boot, after the network. | The serial log: ESP-IDF fails when the ADC1 unit is already in use or memory runs out. |
| `E-49` | Setting up the moisture sensor's ADC channel failed. | At boot, after `E-48`'s step. | The serial log: resetting the pin, creating the calibration converter, or configuring the channel failed. The pin (GPIO0) and the attenuation are fixed in the code, so this is a code or configuration bug. |
| `E-50` | The active buzzer pin couldn't be set as an output, or driven low. Only logged. | At boot, setting up the buzzer, if the device uses `ActiveBuzzer`. | The buzzer pin in `src/main.rs` (GPIO10). |
| `E-51` | The passive buzzer's LEDC timer couldn't be configured. Only logged. | At boot, setting up the buzzer, if the device uses `PassiveBuzzer`. | `BUZZER_FREQUENCY_HZ` in `src/main.rs`, and the serial log. |
| `E-52` | The passive buzzer's LEDC channel couldn't be configured on its pin. Only logged. | At boot, right after `E-51`'s step. | The buzzer pin in `src/main.rs` (GPIO10), and the serial log. |

## Task errors, `E-80` to `E-8F`

These tasks loop forever, so any of these codes is a bug, except `E-86`, which can also be a hardware failure.

| Code | What it means | When it happens | What to check |
|---|---|---|---|
| `E-80` | The sensor task ended. | While running. | The serial log, and `MoistureSensor::run` in `fak-esp/src/moisture.rs`. |
| `E-81` | The display task ended. | While running. | The serial log, and `display_loop` in `fak-esp/src/display.rs`. |
| `E-82` | The publish task ended: two gauges have the same name, or a bug. | Right after the setup if a name is repeated, or while running. | The serial log, and `publish_loop` in `fak-esp/src/mqtt.rs`. |
| `E-83` | The runtime configuration task ended. | While running. | The serial log, and `config_loop` in `fak-esp/src/device_config.rs`. |
| `E-84` | The sound task ended. | While running. | The serial log, and `SoundQueue::run` in `fak-esp/src/sound.rs`. |
| `E-85` | The metrics task ended. | While running. | The serial log, and `metrics_loop` in `fak-esp/src/metrics.rs`. |
| `E-86` | The task that runs the commands of the switches ended: an output didn't go to its safe value, or the lists of switches in the firmware differ. | Right after the setup. | The serial log, and `switch_loop` in `fak-esp/src/switch.rs`. |

## Not yet defined, `E-90` to `E-EF`

No failure uses these codes. A shared area that needs more room takes them in whole blocks of 16.

## Device errors, `E-F0` to `E-FF`

Reusable hardware and tasks live in `fak-esp` or `fak-core` and use the shared codes above.
This range is only for logic that lives in one device's `main.rs`, defined with `DeviceFault`, and listed here.
`lector-humedad` defines none yet.

# A note on why this file fights with pre-built binaries
# --------------------------------------------------------
# `cargo build` downloads pre-built ESP32 tools (the RISC-V GCC, esp-clang,
# cmake, ninja) that were built for a normal Linux distro like Ubuntu.
#
# Those tools expect to find their supporting library files
# (things like libstdc++ and zlib) in standard shared folders like /usr/lib.
#
# NixOS doesn't have those folders, every library lives in its own private folder
# under /nix/store instead, so a foreign, pre-built binary
# can't find anything it needs unless we point it there by hand.
#
# There are two different ways a program can go looking for a library, and
# each one needs its own fix:
#   1. Normal startup: nix-ld (enabled in the NixOS system config, not here)
#      lets foreign binaries start up and find common libraries automatically.
#
#   2. `dlopen`: Rust's `bindgen` (which reads the ESP-IDF C headers to generate
#      Rust code) loads libclang manually, by name, while already running.
#      nix-ld can't help with that, so we point bindgen at the libclang from
#      nixpkgs through LIBCLANG_PATH in `enterShell` below. Nix-built libraries
#      know where their own dependencies live, so nothing else is needed.
#
# Don't export LD_LIBRARY_PATH in this file. It leaks into every program started
# from this shell (editors, language servers like nixd) and makes Nix-built
# programs load the wrong libstdc++, which crashes them.
#
{
  pkgs,
  inputs,
  ...
}:
let
  # A nightly pinned by date, with rust-src (needed for the ESP32) and various rust tools.
  # Nightlies from libc 0.2.191 on (rust-lang/rust#163732) don't build std for espidf: rust-lang/rust#164555.
  # Move the date forward only once a newer nightly passes the gate.
  # To get the sha256 of a new date: nix store prefetch-file https://static.rust-lang.org/dist/<date>/channel-rust-nightly.toml
  rustToolchain = (inputs.fenix.packages.${pkgs.stdenv.system}.toolchainOf {
    channel = "nightly";
    date = "2026-09-15";
    sha256 = "sha256-8MG8lN1cI85KWqQFobgRiIBeKAFYnJ9EmEs7WrF9ITY=";
  }).withComponents [
    "cargo"
    "rustc"
    "rust-src"
    "rust-analyzer"
    "clippy"
    "rustfmt"
  ];
in
{
  packages = [
    rustToolchain

    # provided via Nix so you don't have to wait 20 minutes
    # for `cargo install cargo-espflash espflash ldproxy`
    pkgs.espflash
    pkgs.ldproxy
    pkgs.cargo-generate

    # ESP-IDF C toolchain prerequisites
    # (required because esp-idf-sys compiles C code under the hood)
    # See https://esp-rs.github.io/std-training/02_2_software.html#debianubuntu
    pkgs.python3
    pkgs.cmake
    pkgs.ninja
    pkgs.git
    pkgs.pkg-config
    pkgs.flex
    pkgs.bison
    pkgs.gperf
    pkgs.ccache
    pkgs.libffi
    pkgs.openssl
    pkgs.libusb1

    # Used by the gate
    pkgs.cargo-hack
    pkgs.jq
  ];

  enterShell = ''
    # Recent Espressif esp-clang toolchain builds (like esp-19.1.2, used by
    # ESP-IDF v5.5, and esp-21.1.3, used by v6.1) ship without a libclang.so at all
    # (see https://github.com/espressif/llvm-project/issues/108).
    # When esp-idf-sys detects that, it falls back to looking for a `~/.espup/esp-clang`
    # symlink (created by the `espup` CLI tool, which we don't use here) and otherwise
    # leaves LIBCLANG_PATH untouched.
    #
    # If a future ESP-IDF version picks an esp-clang that ships libclang.so again
    # and the build fails with "libxml2.so.2: cannot open shared object file",
    # bindgen is loading Espressif's libclang instead of this one.
    #
    # This line gives bindgen the libclang that esp-clang no longer ships:
    export LIBCLANG_PATH="${pkgs.libclang.lib}/lib"

    protect-esp-python

    # Git runs the tracked hooks in .githooks, so every clone gets them on its first shell.
    git config core.hooksPath .githooks

    echo "🦀 Rust Toolchain provided by Nix (fenix)!"
    rustc --version
  '';

  # The pedantic lints are on in the root `Cargo.toml`, and the gate fails on them.
  # This script shows them as warnings while you work.
  # See https://devenv.sh/scripts/
  scripts.clippy-pedantic = {
    exec = ''
      cargo clippy --workspace --all-targets --all-features --locked "$@" -- -W clippy::pedantic
    '';
    description = "Run clippy with pedantic lints as warnings";
  };

  # Same lints, but applies the suggestions clippy can fix by itself.
  # `--allow-dirty` lets it run with uncommitted changes in the tree.
  scripts.clippy-pedantic-fix = {
    exec = ''
      clippy-pedantic --fix --allow-dirty "$@"
    '';
    description = "Run clippy-pedantic and apply its automatic fixes";
  };

  # ESP-IDF keeps its Python environments in ~/.espressif, and each one links to the Python in /nix/store that created it.
  # Nix can't see that link, so after a `devenv update` moves Python, its garbage collection deletes the old one and breaks the environment.
  # A garbage collection root tells Nix that the environment uses that Python.
  # The root lives inside the environment: when ESP-IDF deletes the folder, the root goes with it and Nix can free that Python.
  scripts.protect-esp-python = {
    exec = ''
      set -euo pipefail
      shopt -s nullglob
      for link in "$HOME"/.espressif/python_env/*/bin/python3; do
        [ -L "$link" ] || continue
        environment=''${link%/bin/python3}
        python=$(readlink "$link")
        if [ ! -e "$python" ]; then
          echo "warning: $environment links to a Python that no longer exists, so the next ESP-IDF build fails." >&2
          echo "Delete that folder and build: ESP-IDF creates it again." >&2
          continue
        fi
        [[ "$python" == /nix/store/* ]] || continue
        package=/nix/store/$(cut -d/ -f4 <<<"$python")
        root=$environment/.nix-gc-root
        if [ "$(readlink "$root" || true)" != "$package" ]; then
          nix-store --add-root "$root" --realise "$package" >/dev/null
        fi
      done
    '';
    description = "Keep Nix from deleting the Python that ESP-IDF uses";
  };

  # Fails if a line of sdkconfig.defaults is missing from the configuration that ESP-IDF generated.
  # ESP-IDF ignores an unknown or misspelled key, so without this check the build passes with the default value.
  # Cargo names the output folder of the build in use, because old ones stay in `target/`.
  scripts.check-sdkconfig = {
    exec = ''
      set -euo pipefail
      out=$(cargo build --release --locked --message-format=json \
        | jq -r 'select(.reason == "build-script-executed" and (.package_id | contains("esp-idf-sys"))) | .out_dir')
      generated=$out/sdkconfig
      if [ ! -f "$generated" ]; then
        echo "error: no generated sdkconfig in '$out'" >&2
        exit 1
      fi
      missing=$(grep -E '^(CONFIG_|# CONFIG_.* is not set)' sdkconfig.defaults | grep -vxFf "$generated" || true)
      if [ -n "$missing" ]; then
        echo "error: ESP-IDF did not apply these lines of sdkconfig.defaults:" >&2
        echo "$missing" >&2
        exit 1
      fi
      echo "sdkconfig: every line of sdkconfig.defaults was applied"
    '';
    description = "Check that ESP-IDF applied every line of sdkconfig.defaults";
  };

  # Fails if the release firmware doesn't fit in the space it gets in flash.
  # The limit is one OTA slot of the partition table planned for issue #17 (0x1C0000 bytes), smaller than the 4 MB flash.
  # Once `partitions.csv` exists, pass it to espflash with `--partition-table`, which fails by itself, and remove the limit.
  scripts.check-firmware-size = {
    exec = ''
      set -euo pipefail
      max=''${1:-$((0x1C0000))}
      image=$(mktemp)
      trap 'rm -f "$image"' EXIT
      espflash save-image --skip-update-check --chip esp32c3 target/riscv32imc-esp-espidf/release/lector-humedad "$image" >/dev/null
      size=$(stat -c %s "$image")
      echo "firmware: $size of $max bytes ($((size * 100 / max)) %)"
      if [ "$size" -gt "$max" ]; then
        echo "error: the firmware is $((size - max)) bytes too big" >&2
        exit 1
      fi
    '';
    description = "Check that the release firmware fits in its flash slot";
  };

  enterTest = ''
    # devenv test hides stdout when the script succeeds; send it to stderr so results stay visible
    exec 1>&2
    set -e
    cargo fmt --all -- --check
    cargo test-core --locked
    # Everything that compiles for the device uses `--release`, like the firmware, because another profile compiles ESP-IDF again.
    cargo clippy --release --workspace --all-targets --all-features --locked -- -D warnings
    # Checks fak-esp with no features and with each one alone: `--all-features` hides code that needs a feature it doesn't declare.
    cargo hack clippy --release -p fak-esp --each-feature --locked -- -D warnings
    # Clippy skips the examples in the docs, and test-core covers only fak-core.
    # The fak-esp examples are `no_run`: this compiles them for the device and runs nothing.
    cargo test --release --doc -p fak-esp --all-features --locked
    # A link to a feature-gated item breaks only in some builds, so fak-esp is checked with and without its features.
    RUSTDOCFLAGS="-D warnings" cargo doc --release --workspace --no-deps --all-features --locked
    RUSTDOCFLAGS="-D warnings" cargo doc --release -p fak-esp --no-deps --no-default-features --locked
    # `--examples` links the bench firmware too: clippy only checks it.
    cargo build --release --locked --bins --examples
    check-sdkconfig
    check-firmware-size
  '';

  # See full reference at https://devenv.sh/reference/options/
}

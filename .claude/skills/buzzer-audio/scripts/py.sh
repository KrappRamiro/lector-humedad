#!/usr/bin/env bash
# Runs a Python script with numpy from Nix: py.sh <script.py> [args]
exec nix shell --impure --expr 'with import (builtins.getFlake "nixpkgs") {}; python3.withPackages (p: [p.numpy])' -c python3 -I "$@"

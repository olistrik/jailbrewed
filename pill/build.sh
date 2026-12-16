#!/usr/bin/env bash
# Build both programs for the RAPT Pill and make flashable app images:
#   target/firmware.bin, target/probe.bin
#
# FEATURES="wifi https" ./build.sh builds with cargo features (see Cargo.toml).
#
# Needs: the espup "esp" toolchain (~/export-esp.sh), ldproxy, esptool. See README.md.
#
# On NixOS this script adds workarounds:
# 1. Python 3.12 from nixpkgs: ESP-IDF does not support Python 3.14.
# 2. unset PYTHONPATH: a project shell can put its own Python packages on PYTHONPATH,
#    and ESP-IDF rejects them.
# 3. LD_LIBRARY_PATH: bindgen loads the Espressif libclang with dlopen, so nix-ld does not
#    give it libstdc++, zlib, zstd and libxml2.
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_FEATURES="${FEATURES:-}"

if [ -e /etc/NIXOS ]; then
  LIBS=""
  for a in stdenv.cc.cc.lib zlib zstd.out libxml2.out; do
    LIBS="$LIBS:$(nix-build '<nixpkgs>' --no-out-link -A "$a")/lib"
  done
  export LIBS="${LIBS#:}"
  nix-shell -p rustup python312 git gcc --run '
    unset PYTHONPATH
    export LD_LIBRARY_PATH=$LIBS
    . "$HOME/export-esp.sh"
    export PATH="$HOME/.cargo/bin:$PATH"
    cargo build --release --features "$CARGO_FEATURES"
  '
else
  . "$HOME/export-esp.sh"
  cargo build --release --features "$CARGO_FEATURES"
fi

ELF2IMAGE=""
for bin in firmware probe; do
  ELF2IMAGE="$ELF2IMAGE esptool --chip esp32 elf2image --flash-mode dio --flash-freq 40m --flash-size 4MB \
    -o target/$bin.bin target/xtensa-esp32-espidf/release/$bin;"
done
if command -v esptool >/dev/null; then
  bash -c "$ELF2IMAGE"
else
  nix-shell -p esptool --run "$ELF2IMAGE"
fi

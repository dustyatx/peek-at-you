#!/bin/bash
# Builds the Rust core as a universal (arm64 + x86_64) static library:
#   rust/target/universal/libpreview_core.a
# Run by build.sh and by Xcode's "Build Rust core" pre-build step.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=12.0

# Run cargo in a clean, fixed environment. Xcode's pre-build step exports hundreds of
# variables (SDKROOT, ARCHS, CC, ...) that break the zstd C build and also make cargo
# rebuild everything; with `env -i` both Xcode and build.sh get the same environment.
SDK="$(/usr/bin/xcrun --sdk macosx --show-sdk-path)"
CLEAN_ENV=(env -i HOME="$HOME" USER="${USER:-}" TMPDIR="${TMPDIR:-/tmp}" PATH="$PATH"
  SDKROOT="$SDK" MACOSX_DEPLOYMENT_TARGET=12.0)

TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
INSTALLED="$("${CLEAN_ENV[@]}" rustup target list --installed)"
for t in "${TARGETS[@]}"; do
  grep -qx "$t" <<<"$INSTALLED" || "${CLEAN_ENV[@]}" rustup target add "$t"
done

LIBS=()
for t in "${TARGETS[@]}"; do
  "${CLEAN_ENV[@]}" cargo build --release --lib --manifest-path "$ROOT/rust/Cargo.toml" --target "$t"
  LIBS+=("$ROOT/rust/target/$t/release/libpreview_core.a")
done

mkdir -p "$ROOT/rust/target/universal"
lipo -create "${LIBS[@]}" -output "$ROOT/rust/target/universal/libpreview_core.a"
echo "Built $ROOT/rust/target/universal/libpreview_core.a"

#!/bin/bash
# Regenerates licenses/THIRD_PARTY_RUST.txt (licenses of every Rust crate compiled
# into the extension). Run after changing rust/Cargo.toml or rust/Cargo.lock.
# Needs: cargo install --locked cargo-about --features cli
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT/rust"
cargo about generate --fail "$ROOT/licenses/about.hbs" -o "$ROOT/licenses/THIRD_PARTY_RUST.txt"
echo "Wrote licenses/THIRD_PARTY_RUST.txt"

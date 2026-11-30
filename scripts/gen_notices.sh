#!/bin/bash
# Regenerates the third-party notices in licenses/ (shipped inside the app).
# Run after changing rust/Cargo.toml or rust/Cargo.lock. CI checks they're current.
#   THIRD_PARTY_RUST.txt     licenses of every Rust crate compiled into the extension (cargo-about)
#   THIRD_PARTY_NOTICES.txt  NOTICE files those crates require (Apache-2.0 §4d), and where
#                            the source of weak-copyleft components is published
#   THIRD_PARTY_SYNTAXES.md  licenses of the bundled syntax grammars
# Needs: cargo install --locked cargo-about --features cli; python3
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT/rust"
cargo about generate --fail "$ROOT/licenses/about.hbs" -o "$ROOT/licenses/THIRD_PARTY_RUST.txt"
echo "Wrote licenses/THIRD_PARTY_RUST.txt"

cargo metadata --format-version 1 --locked | python3 "$ROOT/scripts/collect_notices.py" > "$ROOT/licenses/THIRD_PARTY_NOTICES.txt"
echo "Wrote licenses/THIRD_PARTY_NOTICES.txt"

cargo run --quiet --release --bin previewhtml -- --acknowledgements > "$ROOT/licenses/THIRD_PARTY_SYNTAXES.md"
echo "Wrote licenses/THIRD_PARTY_SYNTAXES.md"

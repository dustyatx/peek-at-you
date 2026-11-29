#!/bin/bash
# Replaces vendor/mermaid.min.js with the given Mermaid release from npm and prints
# its SHA-256 for vendor/README.md and licenses/THIRD_PARTY_JS.txt.
#   scripts/update_mermaid.sh 12.3.0
set -euo pipefail
VERSION="${1:?usage: $0 <mermaid version>}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
curl -fsSL "https://registry.npmjs.org/mermaid/-/mermaid-$VERSION.tgz" -o "$TMP/m.tgz"
tar -xzf "$TMP/m.tgz" -C "$TMP" package/dist/mermaid.min.js package/LICENSE
cp "$TMP/package/dist/mermaid.min.js" "$ROOT/vendor/mermaid.min.js"
echo "Updated vendor/mermaid.min.js to Mermaid $VERSION"
shasum -a 256 "$ROOT/vendor/mermaid.min.js" 2>/dev/null || sha256sum "$ROOT/vendor/mermaid.min.js"

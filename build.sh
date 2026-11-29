#!/bin/bash
# One-shot build + install of Finder Preview on macOS.
#
#   ./build.sh                 # ad-hoc signed, installs to ~/Applications
#   TEAM_ID=ABCDE12345 ./build.sh   # sign with your Apple Development team instead
#
#   REGEN=1 ./build.sh         # also regenerate FinderPreview.xcodeproj from project.yml
#
# Needs: Xcode (full app, not just Command Line Tools) and Rust (rustup).
set -euo pipefail
cd "$(dirname "$0")"
ROOT="$PWD"
APP_NAME="Finder Preview"
DEST="$HOME/Applications/$APP_NAME.app"

step() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }

[ "$(uname)" = "Darwin" ] || die "This builds a macOS app; run it on a Mac."

step "Checking tools"
if ! xcodebuild -version >/dev/null 2>&1; then
  die "Xcode is required (xcodebuild failed). Install Xcode from the App Store, then run: sudo xcode-select -s /Applications/Xcode.app"
fi
xcodebuild -version | head -1

[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"
command -v rustup >/dev/null 2>&1 || die "Rust (rustup) is required. Install it from https://rustup.rs, then rerun."
cargo --version

# XcodeGen is only needed to regenerate FinderPreview.xcodeproj after editing
# project.yml; the generated project is committed. Set REGEN=1 to regenerate.
XCODEGEN="${XCODEGEN:-xcodegen}"
if [ "${REGEN:-0}" = 1 ] || [ ! -d FinderPreview.xcodeproj ]; then
  command -v "$XCODEGEN" >/dev/null 2>&1 || die "XcodeGen is needed to generate the project: brew install xcodegen (or download a release from https://github.com/yonaskolb/XcodeGen/releases and pass XCODEGEN=/path/to/xcodegen)."
else
  XCODEGEN=""
fi

step "Building Rust core (universal)"
"$ROOT/scripts/build_rust.sh"

if [ -n "$XCODEGEN" ]; then
  step "Generating Xcode project"
  "$XCODEGEN" generate --quiet
fi

step "Building app"
SIGN_ARGS=(CODE_SIGN_IDENTITY=- CODE_SIGN_STYLE=Manual DEVELOPMENT_TEAM=)
if [ -n "${TEAM_ID:-}" ]; then
  SIGN_ARGS=(CODE_SIGN_IDENTITY="Apple Development" CODE_SIGN_STYLE=Automatic DEVELOPMENT_TEAM="$TEAM_ID" -allowProvisioningUpdates)
fi
xcodebuild -project FinderPreview.xcodeproj -target FinderPreview -configuration Release \
  SYMROOT="$ROOT/build" ONLY_ACTIVE_ARCH=NO "${SIGN_ARGS[@]}" build \
  | grep -E "error:|warning: .*(Swift|swift)|BUILD (SUCCEEDED|FAILED)" || true
BUILT="$ROOT/build/Release/$APP_NAME.app"
[ -d "$BUILT/Contents/PlugIns/FinderPreviewExtension.appex" ] || die "Build failed — run without the grep filter to see the full log: xcodebuild -project FinderPreview.xcodeproj -target FinderPreview -configuration Release SYMROOT=\"$ROOT/build\""

step "Installing to $DEST"
pkill -x "$APP_NAME" 2>/dev/null || true
mkdir -p "$HOME/Applications"
rm -rf "$DEST"
cp -R "$BUILT" "$DEST"

step "Registering Quick Look extension"
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
"$LSREGISTER" -f -R -trusted "$DEST" || true
pluginkit -a "$DEST/Contents/PlugIns/FinderPreviewExtension.appex" || true
pluginkit -e use -i local.finderpreview.app.preview || true
open -g "$DEST"   # launching once makes macOS pick the extension up
sleep 2
qlmanage -r >/dev/null 2>&1 || true
qlmanage -r cache >/dev/null 2>&1 || true

step "Done"
echo "Extension status (a leading + means enabled):"
pluginkit -m -v -i local.finderpreview.app.preview || true
echo
echo "Try it:  qlmanage -p \"$ROOT/samples/readme_with_diagrams.md\""
echo "or select any .parquet/.json/.yaml/.md/.mmd/.ipynb or source code file in Finder and press Space."

# Building on macOS

Step-by-step build and verification instructions, written so a person *or* an AI coding agent can follow them exactly. Every step has a command, what success looks like, and what to do when it fails.

> **Agents:** run the commands from the repository root. Run them one at a time and check each result against "Expect" before moving on. When a step fails, look it up in [Troubleshooting](#troubleshooting), apply the fix and rerun the step. After that, work through [Open tasks for the next Mac session](#open-tasks-for-the-next-mac-session).

## 0. What gets built

| Product | Built by | Output |
|---|---|---|
| `libpreview_core.a`: Rust core, universal (arm64 + x86_64) | `scripts/build_rust.sh` (cargo + lipo) | `rust/target/universal/libpreview_core.a` |
| `FinderPreviewExtension.appex`: Quick Look extension (Swift + the Rust lib) | Xcode target `FinderPreviewExtension` | embedded in the app |
| `Finder Preview.app`: host app that carries the extension | Xcode target `FinderPreview` | `build/Release/Finder Preview.app` |

The Xcode project `FinderPreview.xcodeproj` is **generated** from `project.yml` by XcodeGen and committed. Never hand-edit `project.pbxproj`. Edit `project.yml` and regenerate.

The extension target has a pre-build script phase, "Build Rust core", that runs `scripts/build_rust.sh`. Building in Xcode therefore rebuilds Rust too. That script runs cargo with `env -i` on purpose: Xcode's environment variables break the zstd C build. Don't remove that.

## 1. Prerequisites

Run each check:

```bash
xcodebuild -version          # Expect: "Xcode 15.x" or newer. It must be the full Xcode, not just Command Line Tools.
xcode-select -p              # Expect: /Applications/Xcode.app/Contents/Developer
rustup --version             # Expect: a version line
cargo --version
xcodegen --version           # Needed only to regenerate the project (step 3)
```

Fixes:
- `xcodebuild` errors with "requires Xcode" or `xcode-select -p` shows `/Library/Developer/CommandLineTools`: install Xcode from the App Store, then run `sudo xcode-select -s /Applications/Xcode.app && sudo xcodebuild -license accept`.
- Rust is missing: `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal && source ~/.cargo/env`
- XcodeGen is missing: `brew install xcodegen`. **On macOS 14 and older, Homebrew can't build it.** Download the release zip from https://github.com/yonaskolb/XcodeGen/releases instead, unzip it, and pass `XCODEGEN=/path/to/xcodegen/bin/xcodegen` to `build.sh`, or put it on PATH.

The Rust cross-compile targets are added automatically by `scripts/build_rust.sh` (`rustup target add aarch64-apple-darwin x86_64-apple-darwin`).

## 2. Build the Rust core alone (optional, quick sanity check)

```bash
(cd rust && cargo test --release)      # Expect: every "test result: ok", 0 failed
scripts/build_rust.sh                  # Expect last line: "Built .../rust/target/universal/libpreview_core.a"
lipo -archs rust/target/universal/libpreview_core.a   # Expect: "x86_64 arm64"
```

## 3. Regenerate the Xcode project (needed whenever `project.yml` changes)

```bash
xcodegen generate
git status --short FinderPreview.xcodeproj
```

If `git status` lists changes, commit them. CI fails when the committed project doesn't match `project.yml`.

## 4a. Build and install from the command line (recommended)

```bash
./build.sh                 # Build, install to ~/Applications, register the extension
REGEN=1 ./build.sh         # Same, but runs step 3 first
TEAM_ID=ABCDE12345 ./build.sh   # Sign with an Apple Development team instead of ad-hoc
```

Expect, in order: `==> Building Rust core`, `** BUILD SUCCEEDED **`, `==> Installing to ~/Applications/Finder Preview.app`, and finally a `pluginkit` line starting with `+` (enabled), such as:

```
+    local.finderpreview.app.preview(0.1.0)  ...  ~/Applications/Finder Preview.app/Contents/PlugIns/FinderPreviewExtension.appex
```

`build.sh` filters the xcodebuild output down to errors. For the full log, run the build by hand:

```bash
xcodebuild -project FinderPreview.xcodeproj -target FinderPreview -configuration Release \
  SYMROOT="$PWD/build" ONLY_ACTIVE_ARCH=NO \
  CODE_SIGN_IDENTITY=- CODE_SIGN_STYLE=Manual DEVELOPMENT_TEAM= build 2>&1 | tee /tmp/fp_build.log
grep -nE "error:|BUILD (SUCCEEDED|FAILED)" /tmp/fp_build.log
```

## 4b. Build from the Xcode app

1. `open FinderPreview.xcodeproj`
2. Choose the **FinderPreview** scheme and "My Mac", then Product › Build (⌘B). The first build compiles the Rust core for both architectures and takes a few minutes. The progress appears under the "Build Rust core" phase in the Report navigator (⌘9).
3. Install by copying the product: Product › Show Build Folder in Finder, then copy `Finder Preview.app` to `~/Applications`. Open it once. Or just use `./build.sh`, which does the registration for you.
4. To debug the extension, choose the **FinderPreviewExtension** scheme, then Product › Run. When Xcode asks for an app to run, choose **Finder** (or `/usr/bin/qlmanage` with the arguments `-p /path/to/sample`), then press Space on a file. Breakpoints in `PreviewViewController.swift` then work.

Signing: the project ad-hoc signs by default (`CODE_SIGN_IDENTITY = "-"`). If macOS refuses to load an ad-hoc signed extension, pick your team under Signing & Capabilities for both targets, or use `TEAM_ID=… ./build.sh`.

## 5. Verify

Run all of these. Each line says what to expect.

```bash
APP="$HOME/Applications/Finder Preview.app"
APPEX="$APP/Contents/PlugIns/FinderPreviewExtension.appex"

lipo -archs "$APPEX/Contents/MacOS/FinderPreviewExtension"      # x86_64 arm64
codesign --verify --deep --strict "$APP" && echo signed-ok      # signed-ok
ls "$APPEX/Contents/Resources/mermaid.min.js"                    # exists
ls "$APP/Contents/Resources/"THIRD_PARTY_*.txt                   # THIRD_PARTY_JS.txt THIRD_PARTY_RUST.txt
pluginkit -m -v -i local.finderpreview.app.preview               # line starts with "+"
```

Then preview every sample. Each `qlmanage -p` opens a window; check it, then close it (or press Escape) before running the next one:

```bash
for f in samples/*; do echo "== $f"; qlmanage -p "$f" >/dev/null 2>&1; done
```

| Sample | Must show |
|---|---|
| `mixed_types.parquet` | Summary box, table with the first rows, Schema section with timestamps (not "?") |
| `wide_300_cols.parquet` | "first 200 of 300 columns" |
| `empty.parquet` | Summary with 0 rows, no error |
| `nested.json`, `config.yaml` | Tree. Expand all / Collapse all work, Option-click opens a whole subtree, and Text toggles to source. **Copy** puts the text on the clipboard (check with `pbpaste \| head`) |
| `minified.json` | Text view is pretty-printed |
| `broken.json` | Error message, opens in Text view |
| `readme_with_diagrams.md` | Rendered Markdown with 2 diagrams. Rendered/Source toggle works |
| `diagram_only.md`, `bare_diagram.mmd`, `fenced_diagram.mermaid` | One rendered diagram each |

Also check:
- Dark mode (System Settings › Appearance › Dark, then rerun one JSON sample and one `.md` sample): dark background, readable text, dark-themed diagrams.
- Finder itself: select a sample and press Space. Finder can show something different from `qlmanage`, so test both.
- File types: `mdls -name kMDItemContentType samples/*` shows what each file is identified as. Every type listed there must appear in `QLSupportedContentTypes` in `PreviewExtension/Info.plist`.

## Troubleshooting

| Symptom | Fix |
|---|---|
| zstd-sys / cc errors in the "Build Rust core" phase only (cargo works in Terminal) | Xcode's environment variables are leaking into cargo. `scripts/build_rust.sh` must run cargo through `env -i` (it does). Check that nobody removed it. |
| `ld: library 'preview_core' not found` | `rust/target/universal/libpreview_core.a` wasn't built. Run `scripts/build_rust.sh` and read its error. |
| `Undefined symbols … fp_render_html` for one architecture | The universal lib is missing an architecture. Run `lipo -archs rust/target/universal/libpreview_core.a`; it must say `x86_64 arm64`. |
| Undefined symbols such as `_iconv*`, `_SecRandomCopyBytes` or `_CFRelease` | Add the matching library to `OTHER_LDFLAGS` in `project.yml` (`-liconv`, `-framework Security`, `-framework CoreFoundation`), then regenerate (step 3). |
| Build succeeds but `pluginkit` shows no line, or a `-` | Run `pluginkit -e use -i local.finderpreview.app.preview`, open the app once, then run `qlmanage -r; qlmanage -r cache`. Also check System Settings › General › Login Items & Extensions › Quick Look. |
| Extension listed but previews still show the plain system preview | Check the file type with `mdls -name kMDItemContentType <file>`. If it isn't in `QLSupportedContentTypes`, add it, rebuild, then run `qlmanage -r cache`. Another app may also be claiming the type: `qlmanage -m plugins \| grep -i <type>`. |
| Preview window is blank | Read the extension's logs (below). Check that the WKWebView loads, and that the app sandbox allows it (`com.apple.security.network.client` is currently needed for WebKit in the extension). |
| Changes don't appear after a rebuild | `qlmanage -r; qlmanage -r cache; killall Finder`. An old copy may still be registered: `pluginkit -m -v -i local.finderpreview.app.preview` shows the path in use. Delete stale copies from `build/`, DerivedData or elsewhere and rerun `./build.sh`. |
| Ad-hoc signed extension refuses to load (log shows code signing errors) | Use `TEAM_ID=<your team> ./build.sh`. A free Apple ID team works. |

Extension logs: run this in a separate terminal, then trigger a preview:

```bash
log stream --level debug --predicate 'process == "FinderPreviewExtension" OR subsystem == "com.apple.quicklook" OR (process == "qlmanage")'
```

## Open tasks for the next Mac session

These were left for the Mac because they can't be done on Linux. Work through them in order, and tick them off here (change `[ ]` to `[x]`) in the commit that does them.

1. [ ] **Regenerate the Xcode project.** `project.yml` now bundles `licenses/THIRD_PARTY_RUST.txt` and `licenses/THIRD_PARTY_JS.txt` into the app, but the committed `FinderPreview.xcodeproj` predates that change. Run `REGEN=1 ./build.sh`, confirm that `git status` shows `project.pbxproj` changed, and commit it. CI's macOS job fails until this is done.
2. [ ] **Full verification.** Run every check in [step 5](#5-verify), in both light and dark mode, through `qlmanage` and through Finder. Fix whatever fails.
3. [ ] **Hostile files in the real extension.** The Rust tests cover these on Linux. Confirm that the installed extension neither crashes nor hangs:
   ```bash
   mkdir -p /tmp/fp_hostile && cd /tmp/fp_hostile
   python3 -c "print(''.join(' '*i+'k:\n' for i in range(5000)))" > deep_block.yaml
   python3 -c "print('- '*100000+'x')" > dash.yaml
   python3 -c "print('['*100000)" > deep.json
   python3 -c "print('>'*100000)" > quotes.md
   python3 -c "print('<div>'*100000)" > divs.md
   for f in *; do echo "== $f"; time qlmanage -p "$f" >/dev/null 2>&1; done; cd -
   ```
   Expect: each one shows a preview (often an error message or the Text view) within a second or two, and no `FinderPreviewExtension` crash reports appear in `~/Library/Logs/DiagnosticReports/`.
4. [ ] **Is `com.apple.security.network.client` needed?** Remove that key from `PreviewExtension/PreviewExtension.entitlements`, run `./build.sh`, and preview `samples/readme_with_diagrams.md` and `samples/nested.json`. If both still render, including diagrams and Copy, leave the key out and commit. If the preview is blank, restore it and replace the comment above it with the exact log error that shows why it is needed.
5. [ ] **Check that CI will pass.** Locally, run the same checks as `.github/workflows/ci.yml`: `cd rust && cargo fmt --check && cargo clippy --all-targets --release -- -D warnings && cargo test --release`, then `xcodegen generate && git diff --exit-code FinderPreview.xcodeproj`.
6. [ ] **Record the result.** Add the macOS version and Mac model you tested on to the "Tested on" line at the bottom of this file.

Not for the agent to decide; ask the user. These are pending release decisions:
- App name: "Finder Preview" uses Apple's trademark.
- Bundle ID prefix: currently the placeholder `local.finderpreview`. This includes the exported type `local.finderpreview.mermaid`.
- License.
- Whether to ship a signed and notarised download, or source only.
- The git commit email used for public history.

---

Tested on: *(not yet; fill in after task 6)*

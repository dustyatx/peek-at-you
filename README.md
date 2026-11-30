<p align="center"><img src="assets/mascot.png" alt="PeekAtYou mascot: a meerkat in a miner's helmet, goggles and a lab coat" width="220"></p>

<h1 align="center">PeekAtYou</h1>

A macOS Quick Look extension: select a file in Finder, press **Space**.

| Format | Extensions | Preview |
|---|---|---|
| Parquet | `.parquet` `.parq` | Summary (rows, columns, row groups, sizes, codecs, writer), first 500 rows as a table, schema per column (types, compression, sizes, null counts), key/value metadata |
| JSON | `.json` | Foldable tree · **Expand all / Collapse all** · **Tree / Text** toggle · **Copy**. Minified JSON is pretty-printed in Text view |
| YAML | `.yaml` `.yml` | Same as JSON; multi-document files show one tree per document |
| JSON with comments | `.jsonc` `.json5` | Same as JSON; trailing commas allowed |
| TSV | `.tsv` `.tab` | Same table as Parquet: column types, first 500 rows, then **Start / End / jump slider** and scroll to load more. Only the part you look at is read, so file size barely matters (a 148 MB, 3M-row file opens in about 0.3 s). |
| JSON Lines | `.jsonl` `.ndjson` | Same table and paging; keys become columns, nested values shown as JSON |
| SQLite | `.sqlite` `.sqlite3` `.db` `.db3` | Tables and views with row counts, a table picker with paging, and the schema (highlighted SQL). Opened read-only, nothing is written next to the file. |
| Markdown | `.md` `.markdown` … | GitHub-flavoured (tables, task lists, footnotes, front matter) · **Rendered / Source** toggle · **Copy** |
| Mermaid | `.mmd` `.mermaid` | Rendered diagram, with or without ```` ```mermaid ```` fences |
| Jupyter notebook | `.ipynb` | Markdown cells rendered, code cells highlighted in the kernel's language, saved outputs (text, errors, plots, pandas tables, Markdown) · **Notebook / Code** toggle (Code is the notebook as one script) · **Copy** |
| Source code | `.rs` `.py` `.tsx` `.js` `.java` `.go` `.swift` `.kt` `.c` `.cpp` `.sql` `.sh` `.toml` `Dockerfile` … | Syntax highlighted with line numbers · **Highlighted / Plain** toggle · **Copy** |

Markdown code blocks (in `.md` files and notebooks) are highlighted too.

Documents (Markdown, notebooks and source code) open in a tall window, about 90% of the screen height, with the content in a centred column. Parquet, JSON and YAML keep a wider, shorter window.

**Settings.** Open the PeekAtYou app (or its Settings, ⌘,) to pick:
- **Document width**: Small 900 · Medium 1,000 · Large 1,200 · XL 1,440 points (default Large).
- **Text size**: Small 90% · Medium 100% · Large 115% · XL 130%, for every preview (default Large).

The sliders button at the right end of every preview's header opens the app. Settings apply the next time you press Space. The app stores them in the `local.peekatyou.shared` preferences domain, which the sandboxed extension may read (see the two `.entitlements` files). From a terminal: `defaults write local.peekatyou.shared textSize xl` (values `small`, `medium`, `large`, `xl`; keys `textSize`, `documentWindowWidth`).

**One theme.** Every preview is styled by one shared stylesheet (`CSS` in `rust/src/lib.rs`): a set of colour variables for light and dark mode that follows the system appearance. Syntax highlighting only tags tokens with classes (`hl-keyword`, `hl-string`, …); those classes use the same variables, so code, JSON trees and tables share one palette. Change a colour there and it changes everywhere.

`.csv` files: macOS always uses its own CSV previewer, so Quick Look doesn't send CSV files to this extension (the core reads CSV too, with `previewhtml`).

`.ts` files: macOS types `.ts` as MPEG-2 video (`public.mpeg-2-transport-stream`) and always uses its own video previewer for it. Claiming that type, or declaring our own `.ts` type, doesn't change this (tested on macOS 14), so TypeScript `.ts` files get the system preview. `.tsx` and the other extensions listed work. The core itself handles `.ts` correctly (TypeScript, or a short info card for real video), so `previewhtml` works on them.

Option-click a tree node to open or close it and everything inside it.

Comments in YAML and JSONC/JSON5 files show in the tree in muted text: a comment at the end of a line sits next to its key, comment lines above a key sit above it, and header comments sit at the top.

Mermaid diagrams also render inside Markdown, from:
- ```` ```mermaid ```` fences,
- untagged ```` ``` ```` fences whose first line is a Mermaid keyword (`graph`, `flowchart`, `sequenceDiagram`, `pie`, …),
- a `.md` file that is nothing but a bare diagram.

Diagrams follow light/dark mode. Mermaid is bundled, so previews work offline.

## Install

1. Download `PeekAtYou-<version>-macos-universal.zip` from [Releases](https://github.com/dustyatx/peek-at-you/releases) (Apple silicon and Intel, macOS 12 or later).
2. Double-click the zip and move **PeekAtYou.app** to your Applications folder.
3. Open it once. The app is signed but not notarized by Apple, so macOS asks first:
   - **macOS 15 and later:** open it, click **Done** on the warning, then go to **System Settings › Privacy & Security** and click **Open Anyway** next to PeekAtYou.
   - **macOS 14 and earlier:** right-click the app, choose **Open**, then click **Open**.
4. Select a file in Finder and press **Space**. If the old preview still shows, check that PeekAtYou is on under **System Settings › General › Login Items & Extensions › Quick Look**.

### Verify a download

Every release zip is built by [the release workflow](.github/workflows/release.yml) on GitHub's macOS runners, with a signed build provenance attestation. To check that a zip came from this repository and wasn't changed:

```bash
gh attestation verify PeekAtYou-<version>-macos-universal.zip --repo dustyatx/peek-at-you
```

Each release also lists the zip's SHA-256 (`.sha256` file).

### Making a release (maintainers)

Tag a version and push the tag; the workflow builds, attests and publishes it:

```bash
git tag v0.2.0 && git push origin v0.2.0
```

## Build & install (on a Mac)

```bash
./build.sh
```

You need Xcode (the full app) and [Rust](https://rustup.rs). The script builds a universal (Apple Silicon + Intel) app, installs it to `~/Applications/PeekAtYou.app` and registers the extension.

The app is ad-hoc signed for local use. If macOS won't load the extension, sign it with your Apple ID's team (a free account works):

```bash
TEAM_ID=ABCDE12345 ./build.sh
```

Check the extension is enabled: **System Settings › General › Login Items & Extensions › Quick Look › PeekAtYou**, or `pluginkit -m -v -i local.peekatyou.app.preview` (a leading `+` means enabled).

Quick test without Finder:

```bash
qlmanage -p samples/nested.json
```

Step-by-step build, verification and troubleshooting instructions are in [BUILDING.md](BUILDING.md).

To work on it in Xcode, open `PeekAtYou.xcodeproj`. Its pre-build step rebuilds the Rust core. The project is generated from `project.yml` with [XcodeGen](https://github.com/yonaskolb/XcodeGen); after editing `project.yml`, run `REGEN=1 ./build.sh` or `xcodegen generate`. See [CONTRIBUTING.md](CONTRIBUTING.md).

## How it works

```
Finder ──Space──▶ PeekAtYouExtension.appex (Swift, WKWebView)
                     │  fp_render_html(path)  (C ABI)
                     ▼
                  rust/  preview_core  ──▶ one self-contained HTML page
```

- `rust/`: all parsing and HTML generation (`parquet_view.rs`, `tree_view.rs`, `markdown_view.rs`, `code_view.rs`, `notebook_view.rs`). The same page works in any browser; see the test harness below.
- `PreviewExtension/`: a view-based Quick Look extension. It shows the page in a WKWebView so the buttons work (Quick Look's plain HTML previews don't run JavaScript). **Copy** goes through Swift to the system pasteboard. Links open in your default browser.
- `App/`: a minimal host app that carries the extension and declares the file types (`org.apache.parquet`, `public.yaml`, `net.daringfireball.markdown`, `local.peekatyou.mermaid`, `local.peekatyou.ipynb`, and `local.peekatyou.*` types for source files macOS has no type for, such as Rust, Go, Kotlin and TOML).
- `vendor/mermaid.min.js`: Mermaid 12.3.0, injected only for Markdown, Mermaid and notebook files.

### Parquet never loads the whole file

Only the footer (schema + metadata) is read, then just the row groups and pages that hold the first 500 rows. If the file has a page index, it is used to skip everything else; without one, reading stops as soon as 500 rows are decoded. At most 200 columns are decoded.

Measured on a 470 MB file (15M rows, one row group): **3.4 MB read from disk, 12 MB peak memory**, with or without a page index.

### Safety

Raw HTML in Markdown and HTML outputs in notebooks are sanitised (no `<script>`, no event handlers) because the preview runs JavaScript. Mermaid runs with `securityLevel: 'strict'`. Malformed, truncated and deeply nested files are covered by `rust/tests/hostile_input.rs`.

### Limits

| | |
|---|---|
| Parquet rows / columns shown | 500 / 200 |
| JSON/YAML tree | 150,000 nodes; files over 64 MB are shown as text only |
| Text view / Markdown | first 16 MB |
| YAML nesting | 2,000 levels, deeper files are shown as text |
| Markdown lists/quotes nesting | 64 levels, deeper levels are flattened |
| Source code | first 4 MB shown, first 1 MB highlighted; files with lines over 5,000 characters (minified) are shown plain |
| Syntax highlighting time | 1.5 s per preview, then the rest is shown plain |
| TSV / JSON Lines | 500 rows per page, 200 columns; each page reads at most 4 MB at the position you jump to. Row numbers after a jump are estimates (≈) |
| SQLite | 500 rows per page; row counts are skipped (…) if counting takes longer than 0.8 s |
| Notebooks | 96 MB, 2,000 cells, 20,000 characters per text output, 48 MB of images |

The constants live at the top of the Rust modules.

## Test harness (any OS)

```bash
cd rust
cargo test
cargo run --release --bin previewhtml -- ../samples/mixed_types.parquet > /tmp/p.html
# Markdown/Mermaid in a browser: point at a copy of mermaid.min.js next to the output
cargo run --release --bin previewhtml -- --mermaid-src mermaid.min.js ../samples/readme_with_diagrams.md > /tmp/md.html
```

`samples/` has test files for every format, including a broken JSON file and Parquet files that are wide (300 columns), empty, or have mixed nested types.

## Troubleshooting

- **A file shows the old plain-text preview:** another app may have claimed that extension with its own type. Run `mdls -name kMDItemContentType <file>`, then add the reported type to `QLSupportedContentTypes` in `PreviewExtension/Info.plist` and rebuild.
- **Changes don't show up:** run `qlmanage -r; qlmanage -r cache`, or relaunch Finder (Option-right-click the Finder icon › Relaunch).

## License

PeekAtYou is copyright 2026 Dustin Williams - Design Build Run, and source-available under the [PolyForm Noncommercial License 1.0.0](LICENSE.md): you may use, change and share it for any noncommercial purpose. Commercial use needs a separate license from the author.

## Third-party software

PeekAtYou bundles [Mermaid](https://github.com/mermaid-js/mermaid) (MIT) and compiles in Rust crates including Apache Arrow/Parquet, serde_json, yaml-rust2, pulldown-cmark, ammonia, syntect, csv and rusqlite (SQLite is public domain), with syntax grammars from two-face / bat. These keep their own licenses, all permissive or weak copyleft (MPL-2.0, EPL-2.0, used unmodified). Their license texts and required notices are in [`licenses/`](licenses/) and ship inside the app:

- `THIRD_PARTY_RUST.txt`: every Rust crate's license
- `THIRD_PARTY_NOTICES.txt`: Apache NOTICE files and where to get MPL/EPL sources
- `THIRD_PARTY_SYNTAXES.md`: syntax grammar licenses
- `THIRD_PARTY_JS.txt`: Mermaid and its bundled dependencies

`scripts/gen_notices.sh` regenerates the first three.

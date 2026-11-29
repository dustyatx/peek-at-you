<p align="center"><img src="assets/mascot.png" alt="PeekAtYou mascot: a meerkat in a miner's helmet, goggles and a lab coat" width="220"></p>

<h1 align="center">PeekAtYou</h1>

The app is still named Finder Preview in Finder and Quick Look.

A macOS Quick Look extension: select a file in Finder, press **Space**.

| Format | Extensions | Preview |
|---|---|---|
| Parquet | `.parquet` `.parq` | Summary (rows, columns, row groups, sizes, codecs, writer), first 500 rows as a table, schema per column (types, compression, sizes, null counts), key/value metadata |
| JSON | `.json` | Foldable tree · **Expand all / Collapse all** · **Tree / Text** toggle · **Copy**. Minified JSON is pretty-printed in Text view |
| YAML | `.yaml` `.yml` | Same as JSON; multi-document files show one tree per document |
| Markdown | `.md` `.markdown` … | GitHub-flavoured (tables, task lists, footnotes, front matter) · **Rendered / Source** toggle · **Copy** |
| Mermaid | `.mmd` `.mermaid` | Rendered diagram, with or without ```` ```mermaid ```` fences |

Option-click a tree node to open or close it and everything inside it.

Mermaid diagrams also render inside Markdown, from:
- ```` ```mermaid ```` fences,
- untagged ```` ``` ```` fences whose first line is a Mermaid keyword (`graph`, `flowchart`, `sequenceDiagram`, `pie`, …),
- a `.md` file that is nothing but a bare diagram.

Diagrams follow light/dark mode. Mermaid is bundled, so previews work offline.

## Build & install (on a Mac)

```bash
./build.sh
```

You need Xcode (the full app) and [Rust](https://rustup.rs). The script builds a universal (Apple Silicon + Intel) app, installs it to `~/Applications/Finder Preview.app` and registers the extension.

The app is ad-hoc signed for local use. If macOS won't load the extension, sign it with your Apple ID's team (a free account works):

```bash
TEAM_ID=ABCDE12345 ./build.sh
```

Check the extension is enabled: **System Settings › General › Login Items & Extensions › Quick Look › Finder Preview**, or `pluginkit -m -v -i local.finderpreview.app.preview` (a leading `+` means enabled).

Quick test without Finder:

```bash
qlmanage -p samples/nested.json
```

Step-by-step build, verification and troubleshooting instructions are in [BUILDING.md](BUILDING.md).

To work on it in Xcode, open `FinderPreview.xcodeproj`. Its pre-build step rebuilds the Rust core. The project is generated from `project.yml` with [XcodeGen](https://github.com/yonaskolb/XcodeGen); after editing `project.yml`, run `REGEN=1 ./build.sh` or `xcodegen generate`. See [CONTRIBUTING.md](CONTRIBUTING.md).

## How it works

```
Finder ──Space──▶ FinderPreviewExtension.appex (Swift, WKWebView)
                     │  fp_render_html(path)  (C ABI)
                     ▼
                  rust/  preview_core  ──▶ one self-contained HTML page
```

- `rust/`: all parsing and HTML generation (`parquet_view.rs`, `tree_view.rs`, `markdown_view.rs`). The same page works in any browser; see the test harness below.
- `PreviewExtension/`: a view-based Quick Look extension. It shows the page in a WKWebView so the buttons work (Quick Look's plain HTML previews don't run JavaScript). **Copy** goes through Swift to the system pasteboard. Links open in your default browser.
- `App/`: a minimal host app that carries the extension and declares the file types (`org.apache.parquet`, `public.yaml`, `net.daringfireball.markdown`, `local.finderpreview.mermaid`).
- `vendor/mermaid.min.js`: Mermaid 12.3.0, injected only for Markdown/Mermaid files.

### Parquet never loads the whole file

Only the footer (schema + metadata) is read, then just the row groups and pages that hold the first 500 rows. If the file has a page index, it is used to skip everything else; without one, reading stops as soon as 500 rows are decoded. At most 200 columns are decoded.

Measured on a 470 MB file (15M rows, one row group): **3.4 MB read from disk, 12 MB peak memory**, with or without a page index.

### Safety

Raw HTML in Markdown is sanitised (no `<script>`, no event handlers) because the preview runs JavaScript. Mermaid runs with `securityLevel: 'strict'`. Malformed, truncated and deeply nested files are covered by `rust/tests/hostile_input.rs`.

### Limits

| | |
|---|---|
| Parquet rows / columns shown | 500 / 200 |
| JSON/YAML tree | 150,000 nodes; files over 64 MB are shown as text only |
| Text view / Markdown | first 16 MB |
| YAML nesting | 2,000 levels, deeper files are shown as text |
| Markdown lists/quotes nesting | 64 levels, deeper levels are flattened |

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

## Third-party software

Finder Preview bundles [Mermaid](https://github.com/mermaid-js/mermaid) (MIT) and compiles in Rust crates including Apache Arrow/Parquet, serde_json, yaml-rust2, pulldown-cmark and ammonia. Their licenses are in [`licenses/`](licenses/) and are shipped inside the app.

# Contributing

Bug reports with a small sample file are the most useful thing you can send. Please strip anything private from the file first.

## Layout

| Path | What |
|---|---|
| `rust/` | `preview_core`: all parsing and HTML generation. Every format lives here, and it builds and tests on any OS. |
| `PreviewExtension/` | The Quick Look extension (Swift): a WKWebView that shows the page `preview_core` returns. |
| `App/` | Host app that carries the extension and declares the file types. |
| `project.yml` | XcodeGen spec. `PeekAtYou.xcodeproj` is generated from it and committed. |
| `vendor/` | Bundled Mermaid (see `vendor/README.md`). |
| `licenses/` | Third-party notices, bundled into the app. |
| `samples/` | Test files for every format. |

## Working on the Rust core (any OS)

```bash
cd rust
cargo fmt
cargo clippy --all-targets --release -- -D warnings
cargo test --release
cargo run --release --bin previewhtml -- ../samples/nested.json > /tmp/p.html   # open in a browser
```

`tests/hostile_input.rs` runs malformed and deeply nested inputs on a 512 KB stack. That is the size of the thread the extension calls in on. Add a case there for any crash or hang you fix.

Ground rules for the core:
- **Never read a whole large file.** Parquet reads the footer plus the pages it needs. Text formats read a bounded prefix. Limits are constants at the top of each module.
- **Never fail.** Errors render as a message inside the page.
- **Markdown HTML is sanitised** (ammonia) because the preview runs JavaScript. Keep it that way.

## Building the app (macOS)

Full instructions: [BUILDING.md](BUILDING.md).

```bash
./build.sh            # builds, installs to ~/Applications and registers the extension
REGEN=1 ./build.sh    # also regenerates PeekAtYou.xcodeproj after editing project.yml
```

If you change `project.yml`, run `xcodegen generate` and commit the regenerated project. CI checks that they match.

If you change Rust dependencies, run `scripts/gen_notices.sh` (needs `cargo install --locked cargo-about --features cli`) and commit `licenses/`. CI checks that too.

Quick Look caches aggressively. After reinstalling, run `qlmanage -r; qlmanage -r cache`, then test with `qlmanage -p samples/<file>` before trying Finder.

## Security checks

CI (`ci.yml`) lints, tests and builds every push and pull request. Once the repository is public, CodeQL (`codeql.yml`), dependency review on pull requests (`dependency-review.yml`) and the OpenSSF Scorecard (`scorecard.yml`) run as well; they skip themselves while it is private. Dependabot (`.github/dependabot.yml`) proposes weekly Cargo and GitHub Actions updates. After merging a Cargo update, run `scripts/gen_notices.sh` and commit `licenses/`. Report vulnerabilities as described in [SECURITY.md](SECURITY.md).


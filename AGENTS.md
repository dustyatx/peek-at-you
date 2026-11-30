# Notes for AI coding agents

PeekAtYou is a macOS Quick Look extension. It uses a Rust core (`rust/`, which renders files to HTML) and a Swift WKWebView extension (`PreviewExtension/`). Read `README.md` for what it does and `CONTRIBUTING.md` for the layout.

- **Building on a Mac:** follow [`BUILDING.md`](BUILDING.md) step by step. Its last section, **"Open tasks for the next Mac session"**, lists work that still has to be done on a Mac. When you're on macOS, start there and tick items off as you finish them.
- **Building on Linux or any other OS:** only the Rust core builds. Run `cd rust && cargo fmt && cargo clippy --all-targets --release -- -D warnings && cargo test --release`. Swift and Xcode work needs a Mac.
- Never hand-edit `PeekAtYou.xcodeproj`. Edit `project.yml`, run `xcodegen generate`, and commit both.
- After changing Rust dependencies, run `scripts/gen_notices.sh` and commit `licenses/` (crate licenses, NOTICE files and syntax grammar licenses).
- For every crash or hang fixed in the core, add a case to `rust/tests/hostile_input.rs`.
- Pending release decisions belong to the user: app name, bundle ID prefix, license (PolyForm Noncommercial 1.0.0 since 2026-11-29), signing and notarisation, and commit email. Don't change these without asking.

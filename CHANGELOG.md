# Changelog

## Unreleased

First public release.

- Quick Look previews for Parquet, JSON, YAML, Markdown and Mermaid.
- Jupyter notebooks (`.ipynb`, nbformat 3 and 4): rendered Markdown cells, highlighted code cells and saved outputs (streams, errors, images, HTML tables, Markdown).
- Source code previews with syntax highlighting (syntect) and line numbers for Rust, Python, JavaScript, TypeScript (`.tsx`), Java, Go, Swift, Kotlin, C/C++, SQL, shell, TOML and more. Markdown code blocks are highlighted too.
- Documents (Markdown, notebooks, source code) open in a tall window with the content in a centred column.
- Settings in the app: document window width and text size, each Small / Medium / Large / XL (default Large).
- YAML and JSONC/JSON5 comments are shown in the tree view, next to the keys they belong to.
- Renamed the project and app to PeekAtYou (bundle IDs and file types now use the `local.peekatyou` prefix).
- TSV and JSON Lines previews in the Parquet-style table, with range reading: Start / End / jump anywhere / scroll for more, reading only the part shown.
- SQLite previews: tables and views with row counts, table picker with paging, highlighted schema; opened read-only and immutable.
- One shared light/dark theme: syntax colours come from the same CSS variables as the rest of the previews.
- Parquet: summary, schema, key/value metadata and the first 500 rows (at most 200 columns), reading only the pages needed.
- JSON/YAML: foldable tree with Expand all / Collapse all, Tree/Text toggle and Copy.
- Markdown: GitHub-flavoured, sanitised, with inline Mermaid diagrams.
- Hardened against hostile input: deeply nested YAML falls back to text, and deeply nested Markdown/HTML is flattened so it can't stall the sanitiser. Rendering runs on a large-stack thread.

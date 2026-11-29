# Changelog

## Unreleased

First public release.

- Quick Look previews for Parquet, JSON, YAML, Markdown and Mermaid.
- Parquet: summary, schema, key/value metadata and the first 500 rows (at most 200 columns), reading only the pages needed.
- JSON/YAML: foldable tree with Expand all / Collapse all, Tree/Text toggle and Copy.
- Markdown: GitHub-flavoured, sanitised, with inline Mermaid diagrams.
- Hardened against hostile input: deeply nested YAML falls back to text, and deeply nested Markdown/HTML is flattened so it can't stall the sanitiser. Rendering runs on a large-stack thread.

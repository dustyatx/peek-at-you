// C interface of the Rust core (rust/src/lib.rs). Used as the Swift bridging header.
#pragma once

/// Renders the file at `path` (Parquet, JSON, YAML, Markdown or Mermaid) as a
/// complete HTML page. Never returns NULL for a non-NULL path; errors are shown
/// inside the page. Free the result with fp_free_string.
char *fp_render_html(const char *path);

/// Frees a string returned by fp_render_html.
void fp_free_string(char *s);

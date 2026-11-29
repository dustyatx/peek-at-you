// C interface of the Rust core (rust/src/lib.rs). Used as the Swift bridging header.
#pragma once

/// Renders the file at `path` (any supported format) as a
/// complete HTML page. Never returns NULL for a non-NULL path; errors are shown
/// inside the page. Free the result with fp_free_string.
char *fp_render_html(const char *path);

/// Answers a paging request from a table page (TSV, JSON Lines, SQLite).
/// `request` and the result are JSON. Free the result with fp_free_string.
char *fp_rows(const char *path, const char *request);

/// Frees a string returned by fp_render_html or fp_rows.
void fp_free_string(char *s);

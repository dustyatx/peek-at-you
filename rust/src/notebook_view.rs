//! Jupyter notebooks (`.ipynb`, nbformat 4 and the older 3): code cells are
//! syntax highlighted in the kernel's language, Markdown cells are rendered,
//! and saved outputs are shown (text, errors, images, HTML tables, Markdown).
//! The "Code" view is the notebook's code as one script, for copying.

use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use serde_json::Value;

use crate::code_view::{HIGHLIGHT_BUDGET, highlight, syntax_for_token};
use crate::markdown_view::{markdown_to_html_until, sanitize};
use crate::{bytes, doc_page, esc, num, page, toolbar, truncate};

/// Notebooks larger than this are not parsed.
const MAX_BYTES: u64 = 96 * 1024 * 1024;
/// Stop rendering after this many cells.
const MAX_CELLS: usize = 2_000;
/// Text outputs are cut after this many characters.
const MAX_OUTPUT_CHARS: usize = 20_000;
/// Rich HTML outputs larger than this fall back to their text/plain form.
const MAX_HTML_OUTPUT: usize = 512 * 1024;
/// Total size of embedded images, after which images are replaced by a note.
const MAX_IMAGE_BYTES: usize = 48 * 1024 * 1024;

pub fn render(path: &Path) -> String {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let error = |msg: String| {
        page(
            &file_name,
            &format!("<div class=\"error\">{}</div>", esc(&msg)),
        )
    };
    if size > MAX_BYTES {
        return error(format!(
            "This notebook is {}, too large to preview (limit {}).",
            bytes(size),
            bytes(MAX_BYTES)
        ));
    }
    let raw = match crate::read_prefix(path, MAX_BYTES) {
        Ok(b) => b,
        Err(e) => return error(format!("Cannot open file: {e}")),
    };
    let nb: Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(e) => return error(format!("Not a valid notebook (JSON error: {e}).")),
    };
    render_notebook(&file_name, size, &nb)
}

fn render_notebook(file_name: &str, size: u64, nb: &Value) -> String {
    let deadline = Instant::now() + HIGHLIGHT_BUDGET;
    let meta = nb.get("metadata");
    let lang_name = meta
        .and_then(|m| m.pointer("/language_info/name"))
        .or_else(|| meta.and_then(|m| m.pointer("/kernelspec/language")))
        .and_then(Value::as_str)
        .unwrap_or("python");
    let kernel = meta
        .and_then(|m| m.pointer("/kernelspec/display_name"))
        .and_then(Value::as_str)
        .unwrap_or(lang_name);
    let syntax = syntax_for_token(lang_name);
    let comment = match lang_name.to_ascii_lowercase().as_str() {
        "python" | "r" | "julia" | "ruby" | "bash" | "sh" | "perl" => "#",
        "sql" | "haskell" | "lua" => "--",
        _ => "//",
    };

    // nbformat 4: top-level "cells"; nbformat 3: "worksheets"[].cells.
    let cells: Vec<&Value> = match nb.get("cells").and_then(Value::as_array) {
        Some(c) => c.iter().collect(),
        None => nb
            .get("worksheets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|w| w.get("cells").and_then(Value::as_array))
            .flatten()
            .collect(),
    };

    let mut view = String::from("<div class=\"nb\">");
    let mut script = String::new();
    let mut images = 0usize;
    let mut code_cells = 0usize;
    for cell in cells.iter().take(MAX_CELLS) {
        let kind = cell.get("cell_type").and_then(Value::as_str).unwrap_or("");
        // v4 "source", v3 code cells "input".
        let src = text_of(cell.get("source").or_else(|| cell.get("input")));
        match kind {
            "markdown" | "heading" => {
                let src = if kind == "heading" {
                    let level = cell
                        .get("level")
                        .and_then(Value::as_u64)
                        .unwrap_or(1)
                        .clamp(1, 6);
                    format!("{} {src}", "#".repeat(level as usize))
                } else {
                    src
                };
                let (html, _) = markdown_to_html_until(&src, deadline);
                let _ = write!(
                    view,
                    "<div class=\"cell md-cell\"><div class=\"prompt\"></div><article class=\"md\">{html}</article></div>"
                );
            }
            "code" => {
                code_cells += 1;
                let count = cell
                    .get("execution_count")
                    .or_else(|| cell.get("prompt_number"))
                    .and_then(Value::as_u64);
                let n = count.map(|c| c.to_string()).unwrap_or_else(|| " ".into());
                let code = match syntax {
                    Some(s) => highlight(&src, s, deadline).0,
                    None => esc(&src),
                };
                let _ = write!(
                    view,
                    "<div class=\"cell code-cell\"><div class=\"prompt\">In [{}]:</div><pre class=\"src hl\">{code}</pre></div>",
                    esc(&n)
                );
                let outputs = cell.get("outputs").and_then(Value::as_array);
                let mut out_html = String::new();
                let mut out_n = None;
                for o in outputs.into_iter().flatten() {
                    if o.get("output_type")
                        .and_then(Value::as_str)
                        .is_some_and(|t| t == "execute_result" || t == "pyout")
                    {
                        out_n = o
                            .get("execution_count")
                            .or_else(|| o.get("prompt_number"))
                            .and_then(Value::as_u64)
                            .or(count);
                    }
                    render_output(o, &mut out_html, &mut images, deadline);
                }
                if !out_html.is_empty() {
                    let p = out_n.map(|c| format!("Out[{c}]:")).unwrap_or_default();
                    let _ = write!(
                        view,
                        "<div class=\"cell out-cell\"><div class=\"prompt out\">{}</div><div class=\"outputs\">{out_html}</div></div>",
                        esc(&p)
                    );
                }
                if !script.is_empty() {
                    script.push_str("\n\n");
                }
                let _ = writeln!(script, "{comment} In[{}]:\n", n.trim());
                script.push_str(src.trim_end());
                script.push('\n');
            }
            _ => {
                // "raw" and anything unknown.
                let _ = write!(
                    view,
                    "<div class=\"cell raw-cell\"><div class=\"prompt\"></div><pre class=\"src\">{}</pre></div>",
                    esc(&src)
                );
            }
        }
    }
    if cells.len() > MAX_CELLS {
        let _ = write!(
            view,
            "<div class=\"note\">Showing the first {} of {} cells.</div>",
            num(MAX_CELLS as u64),
            num(cells.len() as u64)
        );
    }
    if cells.is_empty() {
        view.push_str("<div class=\"empty\">This notebook has no cells.</div>");
    }
    view.push_str("</div>");

    let meta = format!(
        "{} · {} cell{} ({} code) · {}",
        kernel,
        num(cells.len() as u64),
        if cells.len() == 1 { "" } else { "s" },
        num(code_cells as u64),
        bytes(size)
    );
    let mut body = toolbar("Notebook", "Code", false, true, &meta);
    let _ = write!(
        body,
        "<div id=\"view\">{view}</div><pre id=\"text\" class=\"text\" hidden>{}</pre>",
        esc(&script)
    );
    doc_page(file_name, &body)
}

fn render_output(o: &Value, out: &mut String, images: &mut usize, deadline: Instant) {
    match o.get("output_type").and_then(Value::as_str).unwrap_or("") {
        "stream" => {
            let stderr = o.get("name").and_then(Value::as_str) == Some("stderr");
            // v4 "text", v3 also "text".
            let t = clean_terminal(&text_of(o.get("text")));
            push_text(out, &t, if stderr { "stream stderr" } else { "stream" });
        }
        "error" | "pyerr" => {
            let tb = o
                .get("traceback")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    format!(
                        "{}: {}",
                        o.get("ename").and_then(Value::as_str).unwrap_or("Error"),
                        o.get("evalue").and_then(Value::as_str).unwrap_or("")
                    )
                });
            push_text(out, &clean_terminal(&tb), "stream stderr");
        }
        "execute_result" | "display_data" | "pyout" => {
            // v4 keeps MIME bundles under "data"; v3 put them on the output itself.
            let data = o.get("data").unwrap_or(o);
            let get = |k: &str| data.get(k);
            for (mime, key3) in [("image/png", "png"), ("image/jpeg", "jpeg")] {
                if let Some(v) = get(mime).or_else(|| get(key3)) {
                    let b64: String = text_of(Some(v))
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .collect();
                    if is_base64(&b64) {
                        push_image(out, images, mime, &b64);
                        return;
                    }
                }
            }
            if let Some(v) = get("image/svg+xml").or_else(|| get("svg")) {
                let svg = text_of(Some(v));
                push_image(out, images, "image/svg+xml", &base64(svg.as_bytes()));
                return;
            }
            if let Some(v) = get("text/html").or_else(|| get("html")) {
                let html = text_of(Some(v));
                if html.len() <= MAX_HTML_OUTPUT && !html.trim().is_empty() {
                    let clean = sanitize(&html);
                    if !clean.trim().is_empty() {
                        let _ = write!(out, "<div class=\"output html\">{clean}</div>");
                        return;
                    }
                }
            }
            if let Some(v) = get("text/markdown") {
                let (html, _) = markdown_to_html_until(&text_of(Some(v)), deadline);
                let _ = write!(out, "<div class=\"output md\">{html}</div>");
                return;
            }
            if let Some(v) = get("text/plain")
                .or_else(|| get("text"))
                .or_else(|| get("text/latex"))
            {
                push_text(out, &clean_terminal(&text_of(Some(v))), "");
            }
        }
        _ => {}
    }
}

fn push_text(out: &mut String, t: &str, class: &str) {
    if t.is_empty() {
        return;
    }
    let (shown, cut) = truncate(t, MAX_OUTPUT_CHARS);
    let _ = write!(out, "<pre class=\"output {class}\">{}", esc(shown));
    if cut {
        out.push_str("<span class=\"more\">\n… output truncated</span>");
    }
    out.push_str("</pre>");
}

fn push_image(out: &mut String, images: &mut usize, mime: &str, b64: &str) {
    if *images + b64.len() > MAX_IMAGE_BYTES {
        out.push_str("<div class=\"note\">Image not shown (the notebook's images are too large to preview).</div>");
        return;
    }
    *images += b64.len();
    let _ = write!(
        out,
        "<div class=\"output image\"><img alt=\"\" src=\"data:{mime};base64,{b64}\"></div>"
    );
}

/// Notebook text fields are a string or a list of strings.
fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

/// Drops ANSI colour/cursor escapes and applies carriage returns the way a
/// terminal would (progress bars rewrite their line with `\r`).
fn clean_terminal(s: &str) -> String {
    let mut plain = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                // CSI: parameters, then one final byte in @..~
                for d in chars.by_ref() {
                    if ('@'..='~').contains(&d) {
                        break;
                    }
                }
            } else {
                chars.next();
            }
            continue;
        }
        plain.push(c);
    }
    plain
        .split('\n')
        .map(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            line.rsplit('\r').next().unwrap_or(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_base64(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        o.push(T[(n >> 18) as usize & 63] as char);
        o.push(T[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        o.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encodes() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"<svg/>"), "PHN2Zy8+");
    }

    #[test]
    fn terminal_cleanup() {
        assert_eq!(clean_terminal("\u{1b}[0;31mError\u{1b}[0m: x"), "Error: x");
        assert_eq!(clean_terminal("10%\r50%\r100%\ndone"), "100%\ndone");
        assert_eq!(clean_terminal("a\r\nb"), "a\nb");
    }

    #[test]
    fn renders_v4_notebook() {
        let nb: Value = serde_json::from_str(r##"{
          "nbformat": 4, "nbformat_minor": 5,
          "metadata": {"kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"},
                       "language_info": {"name": "python"}},
          "cells": [
            {"cell_type": "markdown", "metadata": {}, "source": ["# Title\n", "Some *text*"]},
            {"cell_type": "code", "execution_count": 1, "metadata": {}, "source": "import pandas as pd\nprint('hi')",
             "outputs": [
               {"output_type": "stream", "name": "stdout", "text": ["hi\n"]},
               {"output_type": "execute_result", "execution_count": 1, "metadata": {},
                "data": {"text/plain": ["   a\n0  1"], "text/html": ["<table class=\"dataframe\"><tr><td>1</td></tr></table><script>alert(1)</script>"]}},
               {"output_type": "display_data", "metadata": {}, "data": {"image/png": "iVBORw0KGgo=\n", "text/plain": ["<Figure>"]}},
               {"output_type": "error", "ename": "ValueError", "evalue": "bad", "traceback": ["\u001b[0;31mValueError\u001b[0m: bad"]}
             ]},
            {"cell_type": "raw", "metadata": {}, "source": "raw <stuff>"}
          ]
        }"##).unwrap();
        let h = render_notebook("t.ipynb", 100, &nb);
        assert!(h.contains("<h1>Title</h1>"));
        assert!(h.contains("<em>text</em>"));
        assert!(h.contains("In [1]:"));
        assert!(h.contains("Out[1]:"));
        assert!(
            h.contains("class=\"hl-keyword"),
            "code cell not highlighted"
        );
        assert!(h.contains("<table"));
        assert!(!h.contains("alert(1)"));
        assert!(h.contains("data:image/png;base64,iVBORw0KGgo="));
        assert!(h.contains("ValueError: bad"));
        assert!(!h.contains("\u{1b}"));
        assert!(h.contains("raw &lt;stuff&gt;"));
        assert!(h.contains("# In[1]:"));
        assert!(h.contains("Python 3 · 3 cells (1 code)"));
    }

    #[test]
    fn renders_v3_notebook() {
        let nb: Value = serde_json::from_str(
            r#"{
          "nbformat": 3, "metadata": {"name": ""},
          "worksheets": [{"cells": [
            {"cell_type": "heading", "level": 2, "source": "Old"},
            {"cell_type": "code", "language": "python", "input": "x = 1", "prompt_number": 3,
             "outputs": [{"output_type": "pyout", "prompt_number": 3, "text": "1"}]}
          ]}]
        }"#,
        )
        .unwrap();
        let h = render_notebook("old.ipynb", 10, &nb);
        assert!(h.contains("<h2>Old</h2>"));
        assert!(h.contains("In [3]:"));
        assert!(h.contains("Out[3]:"));
    }

    #[test]
    fn rejects_bad_image_data() {
        let nb: Value = serde_json::from_str(r#"{"cells":[{"cell_type":"code","source":"",
          "outputs":[{"output_type":"display_data","data":{"image/png":"\"><script>x</script>","text/plain":"fallback"}}]}]}"#).unwrap();
        let h = render_notebook("x.ipynb", 1, &nb);
        assert!(!h.contains("<script>x"));
        assert!(h.contains("fallback"));
    }
}

//! Renders data files as self-contained HTML preview pages for the macOS
//! Quick Look extension:
//!
//! * Parquet: summary, first rows as a table, schema, key/value metadata.
//! * JSON / YAML: foldable tree (expand/collapse all) and a text view with Copy.
//! * Markdown and Mermaid: rendered document or diagram, plus the source.
//! * Source code: syntax highlighted with line numbers (syntect).
//! * Jupyter notebooks: Markdown cells, highlighted code cells and saved outputs.
//!
//! Every view is wrapped by `page()`, which carries the one shared theme
//! (`CSS`): colour variables for light and dark mode. Syntax highlighting
//! emits classes only, mapped to those same variables.
//!
//! The extension shows the page in a WKWebView. "Copy" posts the text to the
//! `copy` message handler (Swift puts it on the pasteboard); in a normal
//! browser it falls back to `navigator.clipboard`.

use std::ffi::{CStr, CString, c_char};
use std::path::Path;

pub mod code_view;
pub mod comments;
pub mod markdown_view;
pub mod notebook_view;
pub mod parquet_view;
pub mod rows_view;
pub mod sqlite_view;
pub mod tree_view;

pub use parquet_view::Options as ParquetOptions;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Parquet,
    Json,
    Yaml,
    Markdown,
    Mermaid,
    Notebook,
    Code,
    Tsv,
    Csv,
    Jsonl,
    Sqlite,
    /// A real MPEG-2 transport stream video that shares `.ts` with TypeScript.
    Video,
}

/// Picks the format from the extension, falling back to sniffing the content.
pub fn detect(path: &Path) -> Kind {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "parquet" | "parq" | "pq" => return Kind::Parquet,
        "json" | "geojson" | "jsonc" | "json5" => return Kind::Json,
        "yaml" | "yml" => return Kind::Yaml,
        "md" | "markdown" | "mdown" | "mkd" | "mkdn" => return Kind::Markdown,
        "mmd" | "mermaid" => return Kind::Mermaid,
        "ipynb" => return Kind::Notebook,
        "tsv" | "tab" => return Kind::Tsv,
        "csv" => return Kind::Csv,
        "jsonl" | "ndjson" => return Kind::Jsonl,
        "sqlite" | "sqlite3" | "db" | "db3" => return Kind::Sqlite,
        "ts" | "m2ts" if is_mpeg_ts(path) => return Kind::Video,
        _ => {}
    }
    if code_view::syntax_for_path(path).is_some() {
        return Kind::Code;
    }
    let mut head = [0u8; 64];
    let n = std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
        .unwrap_or(0);
    let head = &head[..n];
    if head.starts_with(b"PAR1") {
        return Kind::Parquet;
    }
    if head.starts_with(b"SQLite format 3\0") {
        return Kind::Sqlite;
    }
    match head.iter().find(|b| !b.is_ascii_whitespace()) {
        Some(b'{') | Some(b'[') => Kind::Json,
        // Any other text type the extension is registered for (source code
        // without a grammar, scripts): plain text with line numbers.
        _ => Kind::Code,
    }
}

/// macOS types every `.ts` file as MPEG-2 video, so the extension claims that
/// type to preview TypeScript. Real transport streams are told apart by their
/// 0x47 sync byte repeating every 188 bytes (192 for M2TS/AVCHD) in binary data.
pub fn is_mpeg_ts(path: &Path) -> bool {
    let mut head = [0u8; 192 * 3 + 4];
    let n = std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
        .unwrap_or(0);
    let head = &head[..n];
    let synced =
        |offset: usize, stride: usize| (0..3).all(|i| head.get(offset + i * stride) == Some(&0x47));
    // Video packets are binary; source text never has control bytes.
    let binary = head.iter().any(|&b| b < 0x09 || (0x0e..0x20).contains(&b));
    binary && (synced(0, 188) || synced(4, 192))
}

fn video_page(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    page(
        &name,
        &format!(
            "<div class=\"stats\"><div class=\"stat\"><div class=\"label\">Type</div><div class=\"value\">MPEG-2 transport stream video</div></div>\
             <div class=\"stat\"><div class=\"label\">Size</div><div class=\"value\">{}</div></div></div>\
             <div class=\"note\">PeekAtYou handles <code>.ts</code> files as TypeScript. Open this video in QuickTime Player or another video app to play it.</div>",
            bytes(size)
        ),
    )
}

/// Stack for the render thread. Parsers recurse on nested input, and the
/// extension calls in from a GCD thread with only 512 KB of stack. This is
/// address space reserved up front; pages are only touched as needed.
const RENDER_STACK: usize = 64 * 1024 * 1024;

/// Render any supported file. Never fails: errors are shown inside the page.
/// Runs on its own thread with a large stack (see `RENDER_STACK`).
pub fn render_file(path: &Path) -> String {
    let owned = path.to_path_buf();
    match std::thread::Builder::new()
        .name("preview_core render".into())
        .stack_size(RENDER_STACK)
        .spawn(move || render_file_inline(&owned))
    {
        Ok(handle) => handle.join().unwrap_or_else(|_| crashed_page()),
        Err(_) => render_file_inline(path),
    }
}

fn crashed_page() -> String {
    page(
        "Preview",
        "<div class=\"error\">The preview crashed while reading this file.</div>",
    )
}

fn render_file_inline(path: &Path) -> String {
    match detect(path) {
        Kind::Parquet => parquet_view::render(path, &ParquetOptions::default()),
        Kind::Json => tree_view::render(path, tree_view::Format::Json),
        Kind::Yaml => tree_view::render(path, tree_view::Format::Yaml),
        Kind::Markdown => markdown_view::render(path, markdown_view::Flavor::Markdown),
        Kind::Mermaid => markdown_view::render(path, markdown_view::Flavor::Mermaid),
        Kind::Notebook => notebook_view::render(path),
        Kind::Code => code_view::render(path),
        Kind::Video => video_page(path),
        Kind::Tsv => rows_view::render(path, rows_view::Source::Tsv),
        Kind::Csv => rows_view::render(path, rows_view::Source::Csv),
        Kind::Jsonl => rows_view::render(path, rows_view::Source::Jsonl),
        Kind::Sqlite => sqlite_view::render(path),
    }
}

/// Placeholders in `toolbar()` output that `page()` fills with the file name
/// and the settings button, so every view gets one header row.
const TITLE_SLOT: &str = "<!--fp:title-->";
const SETTINGS_SLOT: &str = "<!--fp:settings-->";

/// Sticky toolbar shared by the tree and document views. Expects the page to
/// contain `#view` (rendered) and `#text` (source) elements.
pub(crate) fn toolbar(
    view_label: &str,
    text_label: &str,
    with_expand: bool,
    view_enabled: bool,
    meta: &str,
) -> String {
    let dis = if view_enabled { "" } else { " disabled" };
    let expand = if with_expand {
        format!(
            "<button id=\"expand\"{dis}>Expand all</button><button id=\"collapse\"{dis}>Collapse all</button>"
        )
    } else {
        String::new()
    };
    format!(
        "<div class=\"toolbar\">{TITLE_SLOT}{expand}\
         <span class=\"seg\"><button id=\"mode-view\" class=\"on\"{dis}>{}</button><button id=\"mode-text\">{}</button></span>\
         <button id=\"copy\">Copy</button><span class=\"meta\">{}</span>{SETTINGS_SLOT}</div>",
        esc(view_label),
        esc(text_label),
        esc(meta)
    )
}

// ---------- shared helpers ----------

pub(crate) fn truncate(s: &str, max_chars: usize) -> (&str, bool) {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => (&s[..idx], true),
        None => (s, false),
    }
}

pub(crate) fn read_prefix(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path)?
        .take(limit)
        .read_to_end(&mut buf)?;
    Ok(buf)
}

pub(crate) fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            '\0' => {}
            c => o.push(c),
        }
    }
    o
}

pub(crate) fn num(n: u64) -> String {
    let s = n.to_string();
    let mut o = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            o.push(',');
        }
        o.push(ch);
    }
    o
}

pub(crate) fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

pub(crate) fn page(title: &str, body: &str) -> String {
    page_with_class(title, body, "")
}

/// A page for reading documents (Markdown, notebooks, code): content in a
/// centred column of limited width. The extension opens these in a tall window.
pub(crate) fn doc_page(title: &str, body: &str) -> String {
    page_with_class(title, body, "doc")
}

/// One compact header row: file name, the view's controls (if any), file
/// info and the settings button.
fn header(title: &str, body: &str) -> String {
    let name = format!(
        "<span class=\"title\" title=\"{t}\">{t}</span>",
        t = esc(title)
    );
    let settings = "<button id=\"settings\" class=\"icon\" title=\"Preview settings\" aria-label=\"Preview settings\" hidden>\
        <svg viewBox=\"0 0 16 16\" width=\"14\" height=\"14\" aria-hidden=\"true\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.4\" stroke-linecap=\"round\"><path d=\"M2 4h12M2 8h12M2 12h12\"/><circle cx=\"5\" cy=\"4\" r=\"1.7\" fill=\"var(--btn)\"/><circle cx=\"11\" cy=\"8\" r=\"1.7\" fill=\"var(--btn)\"/><circle cx=\"7\" cy=\"12\" r=\"1.7\" fill=\"var(--btn)\"/></svg></button>";
    if body.contains(TITLE_SLOT) {
        body.replacen(TITLE_SLOT, &name, 1)
            .replacen(SETTINGS_SLOT, settings, 1)
    } else {
        format!("<div class=\"toolbar\">{name}<span class=\"meta\"></span>{settings}</div>{body}")
    }
}

fn page_with_class(title: &str, body: &str, class: &str) -> String {
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta name="color-scheme" content="light dark"><title>{t}</title><style>{css}</style></head>
<body class="{class}" data-mode="view">{body}<script>{js}</script></body></html>"#,
        t = esc(title),
        body = header(title, body),
        css = CSS,
        js = JS
    )
}

const CSS: &str = r#"
:root{--bg:#fff;--fg:#1d1d1f;--muted:#6e6e73;--line:#e5e5ea;--head:#f5f5f7;--stripe:#fafafc;--accent:#0a66d8;--err:#c4281c;--errbg:#fdecea;
  --key:#8a2be2;--str:#1a7f37;--num:#0a66d8;--bool:#b35900;--btn:#fff;--btnon:#e8f0fe;
  --kw:#ad1f7a;--fn:#0b6e8a;--type:#6f42c1;--imgbg:#fff}
@media (prefers-color-scheme: dark){:root{--bg:#1e1e1e;--fg:#f2f2f7;--muted:#98989d;--line:#3a3a3c;--head:#2c2c2e;--stripe:#232325;--accent:#4a9eff;--err:#ff6b5e;--errbg:#3a1f1d;
  --key:#c792ea;--str:#8fd18f;--num:#79b8ff;--bool:#ffab70;--btn:#2c2c2e;--btnon:#1f3a5f;
  --kw:#ff7ab2;--fn:#67d4e8;--type:#d2a8ff;--imgbg:#fff}}
*{box-sizing:border-box}
html,body{margin:0;background:var(--bg);color:var(--fg);font:13px -apple-system,BlinkMacSystemFont,"Helvetica Neue",sans-serif}
body{padding:0 18px 24px}
body.doc{max-width:1000px;margin:0 auto;padding:0 28px 40px}
body.doc .md{max-width:none}
h1{font-size:17px;font-weight:600;margin:0 0 12px;word-break:break-all}
h2{font-size:14px;font-weight:600;margin:20px 0 8px;display:inline-block}
.sub{font-weight:400;color:var(--muted);font-size:12px;margin-left:6px}
summary{cursor:pointer}
summary h2{margin:20px 0 8px}
.stats{display:flex;flex-wrap:wrap;gap:8px}
.stat{background:var(--head);border:1px solid var(--line);border-radius:8px;padding:6px 10px;min-width:90px}
.stat .label{font-size:10px;text-transform:uppercase;letter-spacing:.04em;color:var(--muted)}
.stat .value{font-size:13px;font-weight:500;margin-top:2px;font-variant-numeric:tabular-nums}
.scroll{overflow:auto;max-height:70vh;border:1px solid var(--line);border-radius:8px}
table{border-collapse:separate;border-spacing:0;font-size:12px}
th,td{padding:4px 10px;border-bottom:1px solid var(--line);border-right:1px solid var(--line);text-align:left;white-space:nowrap;vertical-align:top}
th{position:sticky;top:0;background:var(--head);font-weight:600;z-index:1}
table.data td{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;max-width:420px;overflow:hidden;text-overflow:ellipsis}
tbody tr:nth-child(even) td{background:var(--stripe)}
.cname{font-weight:600}
.ctype{font-weight:400;color:var(--muted);font-size:10px;font-family:ui-monospace,Menlo,monospace}
.rownum{color:var(--muted);text-align:right;position:sticky;left:0;background:var(--head)}
th.rownum{z-index:2}
.num{text-align:right;font-variant-numeric:tabular-nums}
.null{color:var(--muted);font-style:italic}
.mono{font-family:ui-monospace,SFMono-Regular,Menlo,monospace}
.wrap{white-space:pre-wrap;word-break:break-all;max-width:700px}
.error{color:var(--err);background:var(--errbg);border-radius:8px;padding:10px 12px;margin:12px 0}
.note{color:var(--muted);margin:8px 0}
.empty{color:var(--muted);padding:12px 0}

/* row paging (TSV, JSON Lines, SQLite) */
.pager{display:flex;align-items:center;gap:8px;margin:0 0 8px;font-size:12px;color:var(--muted)}
.pager button,.pager select{font:inherit;font-size:12px;color:var(--fg);background:var(--btn);border:1px solid var(--line);border-radius:6px;padding:3px 10px;cursor:pointer}
.pager input[type=range]{flex:1;max-width:420px;accent-color:var(--accent)}

/* toolbar */
.toolbar{position:sticky;top:0;z-index:5;display:flex;flex-wrap:wrap;align-items:center;gap:6px;padding:6px 0;background:var(--bg);border-bottom:1px solid var(--line);margin-bottom:10px}
.toolbar .title{font-weight:600;font-size:13px;margin-right:6px;max-width:40%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.toolbar button.icon{display:inline-flex;align-items:center;padding:3px 6px;color:var(--muted)}
.toolbar button.icon:hover{color:var(--fg)}
.toolbar button{font:inherit;font-size:12px;color:var(--fg);background:var(--btn);border:1px solid var(--line);border-radius:6px;padding:3px 10px;cursor:pointer}
.toolbar button:hover:not(:disabled){border-color:var(--accent)}
.toolbar button:disabled{opacity:.4;cursor:default}
.toolbar .seg{display:inline-flex}
.toolbar .seg button{border-radius:0}
.toolbar .seg button:first-child{border-radius:6px 0 0 6px}
.toolbar .seg button:last-child{border-radius:0 6px 6px 0;border-left:none}
.toolbar .seg button.on{background:var(--btnon);border-color:var(--accent);color:var(--accent)}
.toolbar .meta{color:var(--muted);font-size:12px;margin-left:auto}
.toolbar button.done{color:var(--str);border-color:var(--str)}

/* tree */
.tree{font:12px/1.55 ui-monospace,SFMono-Regular,Menlo,monospace}
.tree details>summary{list-style:none;padding-left:14px;position:relative;border-radius:4px}
.tree details>summary::-webkit-details-marker{display:none}
.tree details>summary::before{content:"";position:absolute;left:2px;top:.5em;border:4px solid transparent;border-left:5px solid var(--muted);border-right:0;transition:transform .1s}
.tree details[open]>summary::before{transform:rotate(90deg);transform-origin:2px 4px}
.tree details>summary:hover{background:var(--head)}
.tree details[open]>summary>.ell{display:none}
.tree .ch{margin-left:5px;padding-left:12px;border-left:1px solid var(--line)}
.tree .l{padding-left:14px;white-space:pre-wrap;word-break:break-word}
.tree .end{padding-left:14px}
.tree .k{color:var(--key)}
.tree .i{color:var(--muted)}
.tree .lbl{color:var(--muted);font-weight:600}
.tree .p{color:var(--muted)}
.tree .c{color:var(--muted);font-size:11px;margin-left:8px;font-family:-apple-system,sans-serif}
.tree details[open]>summary>.c{opacity:.6}
.tree .str{color:var(--str)}
.tree .num{color:var(--num);text-align:left}
.tree .bool{color:var(--bool)}
.tree .more{color:var(--muted);font-style:italic}
.tree .cm{color:var(--muted);font-style:italic;white-space:pre-wrap}
.tree div.cm{padding-left:14px}
.tree span.cm{margin-left:1.5em}
pre.text{font:12px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace;margin:0;white-space:pre;overflow:auto;padding:10px 12px;background:var(--head);border:1px solid var(--line);border-radius:8px;user-select:text;-webkit-user-select:text}
[hidden]{display:none!important}

/* markdown */
.md{max-width:880px;font-size:14px;line-height:1.6}
.md h1,.md h2{border-bottom:1px solid var(--line);padding-bottom:.25em;display:block}
.md h1{font-size:1.8em;margin:.8em 0 .5em}.md h2{font-size:1.4em;margin:1.2em 0 .5em}.md h3{font-size:1.15em;margin:1.1em 0 .4em}
.md a{color:var(--accent)}
.md code{font:12.5px ui-monospace,SFMono-Regular,Menlo,monospace;background:var(--head);padding:.15em .35em;border-radius:4px}
.md pre{background:var(--head);border:1px solid var(--line);border-radius:8px;padding:10px 12px;overflow:auto}
.md pre code{background:none;padding:0}
.md blockquote{margin:0;padding:0 1em;color:var(--muted);border-left:3px solid var(--line)}
.md table{border:1px solid var(--line);border-radius:6px;margin:.8em 0}
.md th{position:static}
.md td,.md th{white-space:normal}
.md img{max-width:100%}
.md hr{border:none;border-top:1px solid var(--line);margin:1.5em 0}
.md ul.contains-task-list,.md li:has(>input[type=checkbox]){list-style:none}
.md pre.frontmatter{font-size:12px;color:var(--muted)}
/* mermaid */
.diagram{margin:1em 0;text-align:center;overflow:auto}
pre.mermaid{background:transparent;border:none;display:block;text-align:left;margin:0;padding:0}
pre.mermaid[data-processed]{text-align:center}
pre.mermaid:not([data-processed]),pre.mermaid.failed{font:12px ui-monospace,Menlo,monospace;background:var(--head);border:1px solid var(--line);border-radius:8px;padding:10px 12px;white-space:pre}
pre.mermaid svg{max-width:100%;height:auto;margin:0 auto;display:block}

/* source code */
.code{display:flex;align-items:flex-start;background:var(--head);border:1px solid var(--line);border-radius:8px;overflow:auto;max-width:100%}
.code pre{font:12px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace;margin:0;padding:10px 12px;white-space:pre}
.code .gutter{position:sticky;left:0;text-align:right;color:var(--muted);background:var(--head);border-right:1px solid var(--line);padding-right:8px;user-select:none;-webkit-user-select:none;opacity:.8}
.code .src{flex:1;user-select:text;-webkit-user-select:text}
/* syntax colours: classes from code_view::highlight, colours from the theme above */
.hl .hl-comment{color:var(--muted);font-style:italic}
.hl .hl-string,.hl .hl-markup.hl-inserted{color:var(--str)}
.hl .hl-constant.hl-character.hl-escape,.hl .hl-string .hl-constant{color:var(--bool)}
.hl .hl-constant.hl-numeric{color:var(--num)}
.hl .hl-constant.hl-language,.hl .hl-constant.hl-other,.hl .hl-support.hl-constant,.hl .hl-variable.hl-language{color:var(--bool)}
.hl .hl-keyword,.hl .hl-storage,.hl .hl-entity.hl-name.hl-tag{color:var(--kw)}
.hl .hl-keyword.hl-operator,.hl .hl-punctuation{color:inherit}
.hl .hl-keyword.hl-operator.hl-word,.hl .hl-keyword.hl-operator.hl-logical.hl-python{color:var(--kw)}
.hl .hl-entity.hl-name.hl-function,.hl .hl-support.hl-function,.hl .hl-variable.hl-function,.hl .hl-meta.hl-function-call .hl-variable.hl-function{color:var(--fn)}
.hl .hl-entity.hl-name.hl-type,.hl .hl-entity.hl-name.hl-class,.hl .hl-entity.hl-name.hl-struct,.hl .hl-entity.hl-name.hl-enum,.hl .hl-entity.hl-name.hl-trait,.hl .hl-entity.hl-name.hl-interface,.hl .hl-support.hl-type,.hl .hl-support.hl-class,.hl .hl-entity.hl-other.hl-inherited-class,.hl .hl-storage.hl-type.hl-primitive,.hl .hl-storage.hl-type.hl-numeric{color:var(--type)}
.hl .hl-entity.hl-other.hl-attribute-name,.hl .hl-meta.hl-decorator,.hl .hl-meta.hl-annotation,.hl .hl-entity.hl-name.hl-decorator,.hl .hl-meta.hl-attribute{color:var(--bool)}
.hl .hl-entity.hl-name.hl-tag,.hl .hl-meta.hl-mapping.hl-key,.hl .hl-entity.hl-name.hl-key,.hl .hl-support.hl-type.hl-property-name{color:var(--key)}
.hl .hl-markup.hl-heading{color:var(--accent);font-weight:600}
.hl .hl-markup.hl-bold{font-weight:600}.hl .hl-markup.hl-italic{font-style:italic}
.hl .hl-markup.hl-deleted,.hl .hl-invalid{color:var(--err)}

/* notebooks */
.nb{max-width:none}
.cell{display:grid;grid-template-columns:64px minmax(0,1fr);column-gap:8px;margin:0 0 10px}
.cell .prompt{font:11px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace;color:var(--muted);text-align:right;padding-top:10px;white-space:nowrap}
.cell .prompt.out{color:var(--bool)}
.cell pre.src{font:12px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace;margin:0;padding:8px 12px;background:var(--head);border:1px solid var(--line);border-radius:8px;overflow:auto;white-space:pre;user-select:text;-webkit-user-select:text}
.md-cell .md{max-width:880px;padding:0 2px}
.md-cell .md>:first-child{margin-top:.2em}
.out-cell{margin-top:-4px}
.outputs{min-width:0;padding-top:6px}
.output{margin:0 0 6px}
pre.output{font:12px/1.45 ui-monospace,SFMono-Regular,Menlo,monospace;white-space:pre-wrap;word-break:break-word;padding:2px 0;user-select:text;-webkit-user-select:text}
pre.output.stderr{background:var(--errbg);border-radius:6px;padding:6px 10px}
.output.image img{max-width:100%;height:auto;background:var(--imgbg);border-radius:4px}
.output.html{overflow:auto;max-height:70vh}
.output.html table{border:1px solid var(--line);margin:2px 0}
.output.html th{position:static}
.output .more{color:var(--muted);font-style:italic}
"#;

const JS: &str = r#"
(function(){
  function $(id){return document.getElementById(id)}
  var view=$('view'), text=$('text');
  // Mermaid diagrams (mermaid.js is injected by the extension).
  if(window.mermaid && document.querySelector('pre.mermaid')){
    try{
      var dark=window.matchMedia&&matchMedia('(prefers-color-scheme: dark)').matches;
      mermaid.initialize({startOnLoad:false,theme:dark?'dark':'default',securityLevel:'strict'});
      mermaid.run({querySelector:'pre.mermaid',suppressErrors:false}).catch(function(e){
        document.querySelectorAll('pre.mermaid:not([data-processed])').forEach(function(p){p.classList.add('failed')});
        var d=document.createElement('div');d.className='error';d.textContent='Mermaid: '+(e&&e.message||e);
        (view||document.body).insertBefore(d,(view||document.body).firstChild);
      });
    }catch(e){}
  }
  var gear=$('settings');
  try{ if(gear&&window.webkit&&webkit.messageHandlers&&webkit.messageHandlers.settings){
    gear.hidden=false; gear.onclick=function(){webkit.messageHandlers.settings.postMessage('open')};
  } }catch(e){}
  if(!text) return;
  function setAll(open){ if(!view) return;
    view.querySelectorAll('details').forEach(function(d){d.open=open});
    if(!open) view.querySelectorAll('details.root').forEach(function(d){d.open=true});
  }
  function setMode(m){
    document.body.dataset.mode=m;
    if(view) view.hidden = m!=='view';
    text.hidden = m!=='text';
    $('mode-view').classList.toggle('on', m==='view');
    $('mode-text').classList.toggle('on', m==='text');
    if($('expand')) $('expand').disabled = $('collapse').disabled = (m!=='view') || $('mode-view').disabled;
  }
  if($('expand')){ $('expand').onclick=function(){setAll(true)}; $('collapse').onclick=function(){setAll(false)}; }
  $('mode-view').onclick=function(){setMode('view')};
  $('mode-text').onclick=function(){setMode('text')};
  $('copy').onclick=function(){
    var s=text.textContent, b=$('copy');
    function ok(){b.textContent='Copied';b.classList.add('done');setTimeout(function(){b.textContent='Copy';b.classList.remove('done')},1200)}
    try{ if(window.webkit&&webkit.messageHandlers&&webkit.messageHandlers.copy){webkit.messageHandlers.copy.postMessage(s);ok();return} }catch(e){}
    if(navigator.clipboard){navigator.clipboard.writeText(s).then(ok,function(){})}
  };
  // Option-click a node to open/close it and everything inside it.
  if(view) view.addEventListener('click',function(e){
    var sum=e.target.closest('summary'); if(!sum||!e.altKey) return;
    e.preventDefault(); var d=sum.parentElement, open=!d.open; d.open=open;
    d.querySelectorAll('details').forEach(function(x){x.open=open});
  });
  // Cmd/Ctrl+A in text mode selects only the text.
  document.addEventListener('keydown',function(e){
    if((e.metaKey||e.ctrlKey)&&e.key==='a'&&!text.hidden){e.preventDefault();var r=document.createRange();r.selectNodeContents(text);var s=getSelection();s.removeAllRanges();s.addRange(r)}
  });
  setMode(document.body.dataset.mode||'view');
})();
"#;

// ---------- C ABI for the Swift extension ----------

/// Returns a heap-allocated UTF-8 HTML page for the file; free it with
/// `fp_free_string`.
///
/// # Safety
/// `path` must be a valid NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_render_html(path: *const c_char) -> *mut c_char {
    let html = std::panic::catch_unwind(|| {
        if path.is_null() {
            return page("Preview", "<div class=\"error\">No file path given.</div>");
        }
        let p = unsafe { CStr::from_ptr(path) }
            .to_string_lossy()
            .into_owned();
        render_file(Path::new(&p))
    })
    .unwrap_or_else(|_| crashed_page());
    CString::new(html.replace('\0', ""))
        .unwrap_or_default()
        .into_raw()
}

/// Answers a paging request from a table page (TSV/CSV, JSON Lines, SQLite):
/// `request` is the page's JSON, the result is JSON. Free with `fp_free_string`.
///
/// # Safety
/// `path` and `request` must be valid NUL-terminated strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_rows(path: *const c_char, request: *const c_char) -> *mut c_char {
    if path.is_null() || request.is_null() {
        return std::ptr::null_mut();
    }
    let p = unsafe { CStr::from_ptr(path) }
        .to_string_lossy()
        .into_owned();
    let r = unsafe { CStr::from_ptr(request) }
        .to_string_lossy()
        .into_owned();
    let out = std::thread::Builder::new()
        .stack_size(RENDER_STACK)
        .spawn(move || rows_view::rows_request(Path::new(&p), &r))
        .ok()
        .and_then(|h| h.join().ok())
        .unwrap_or_else(|| "{\"error\":\"failed\"}".to_string());
    CString::new(out.replace('\0', ""))
        .unwrap_or_default()
        .into_raw()
}

/// Frees a string returned by `fp_render_html` or `fp_rows`.
///
/// # Safety
/// `s` must come from `fp_render_html` and not be freed twice.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fp_free_string(s: *mut c_char) {
    if !s.is_null() {
        drop(unsafe { CString::from_raw(s) });
    }
}

//! Markdown (GitHub-flavoured) and Mermaid.
//!
//! Mermaid diagrams are found in:
//! * ```` ```mermaid ```` fenced blocks inside Markdown,
//! * untagged ```` ``` ```` fences whose content starts with a Mermaid keyword,
//! * standalone `.mmd` / `.mermaid` files, with or without the fences,
//! * Markdown files whose entire content is a bare Mermaid diagram.
//!
//! Diagrams are emitted as `<pre class="mermaid">source</pre>`; the page script
//! renders them with mermaid.js when it is present (the extension injects the
//! bundled copy). Raw HTML in Markdown is sanitised, so documents can't run
//! scripts in the preview.

use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::code_view::{HIGHLIGHT_BUDGET, highlight, syntax_for_token};
use crate::{bytes, doc_page, esc, page, read_prefix, toolbar};

const MAX_BYTES: u64 = 16 * 1024 * 1024;

const MERMAID_KEYWORDS: &[&str] = &[
    "graph",
    "flowchart",
    "sequenceDiagram",
    "classDiagram",
    "classDiagram-v2",
    "stateDiagram",
    "stateDiagram-v2",
    "erDiagram",
    "journey",
    "gantt",
    "pie",
    "quadrantChart",
    "requirementDiagram",
    "requirement",
    "gitGraph",
    "C4Context",
    "C4Container",
    "C4Component",
    "C4Dynamic",
    "C4Deployment",
    "mindmap",
    "timeline",
    "zenuml",
    "sankey",
    "sankey-beta",
    "xychart",
    "xychart-beta",
    "block",
    "block-beta",
    "packet",
    "packet-beta",
    "kanban",
    "architecture",
    "architecture-beta",
    "radar",
    "radar-beta",
    "treemap",
    "treemap-beta",
];

/// True if `src` (without fences) starts like a Mermaid diagram. Skips blank
/// lines, `%%` comments/directives and a leading `---` front-matter block.
pub fn looks_like_mermaid(src: &str) -> bool {
    let mut lines = src.lines().map(str::trim).peekable();
    while let Some(l) = lines.peek() {
        if l.is_empty() || l.starts_with("%%") {
            lines.next();
        } else {
            break;
        }
    }
    if lines.peek() == Some(&"---") {
        lines.next();
        for l in lines.by_ref() {
            if l == "---" {
                break;
            }
        }
    }
    for l in lines {
        if l.is_empty() || l.starts_with("%%") {
            continue;
        }
        let first = l
            .split(|c: char| c.is_whitespace() || c == ':' || c == ';')
            .next()
            .unwrap_or("");
        return MERMAID_KEYWORDS
            .iter()
            .any(|k| k.eq_ignore_ascii_case(first));
    }
    false
}

/// If the whole text is a single ```` ``` ```` / ```` ```mermaid ```` fence, return its body.
fn strip_fence(text: &str) -> Option<&str> {
    let t = text.trim();
    let fence = if t.starts_with("```") {
        "```"
    } else if t.starts_with("~~~") {
        "~~~"
    } else {
        return None;
    };
    let first_nl = t.find('\n')?;
    let info = t[fence.len()..first_nl].trim();
    if !(info.is_empty() || info.eq_ignore_ascii_case("mermaid")) {
        return None;
    }
    let body = t[first_nl + 1..].trim_end();
    let body = body.strip_suffix(fence)?;
    if body.contains(&format!("\n{fence}")) {
        return None; // more than one block: it's a document, not a lone diagram
    }
    Some(body)
}

pub enum Flavor {
    Markdown,
    Mermaid,
}

pub fn render(path: &Path, flavor: Flavor) -> String {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let raw = match read_prefix(path, MAX_BYTES) {
        Ok(b) => b,
        Err(e) => {
            return page(
                &file_name,
                &format!(
                    "<div class=\"error\">Cannot open file: {}</div>",
                    esc(&e.to_string())
                ),
            );
        }
    };
    let mut text = String::from_utf8_lossy(&raw).into_owned();
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    let truncated = size > MAX_BYTES;

    // A lone diagram (Mermaid file, or a Markdown file that is just a diagram).
    let diagram = strip_fence(&text)
        .filter(|b| looks_like_mermaid(b) || matches!(flavor, Flavor::Mermaid))
        .or_else(|| looks_like_mermaid(&text).then_some(text.as_str()));

    let (label, rendered, diagrams) = match diagram {
        Some(src) => (
            "Mermaid",
            format!(
                "<div class=\"diagram\"><pre class=\"mermaid\">{}</pre></div>",
                esc(src.trim())
            ),
            1,
        ),
        None => {
            let (html, n) = markdown_to_html(&text);
            (
                "Markdown",
                format!("<article class=\"md\">{html}</article>"),
                n,
            )
        }
    };

    let mut meta = format!("{label} · {}", bytes(size));
    if label == "Markdown" && diagrams > 0 {
        let _ = write!(
            meta,
            " · {diagrams} diagram{}",
            if diagrams == 1 { "" } else { "s" }
        );
    }

    let mut body = toolbar("Rendered", "Source", false, true, &meta);
    if truncated {
        let _ = write!(
            body,
            "<div class=\"note\">Showing the first {} of the file.</div>",
            bytes(MAX_BYTES)
        );
    }
    let _ = write!(
        body,
        "<div id=\"view\">{rendered}</div><pre id=\"text\" class=\"text\" hidden>{}</pre>",
        esc(&text)
    );
    if label == "Markdown" {
        doc_page(&file_name, &body)
    } else {
        page(&file_name, &body)
    }
}

/// Markdown → sanitised HTML. Returns the HTML and the number of Mermaid diagrams.
pub fn markdown_to_html(text: &str) -> (String, usize) {
    markdown_to_html_until(text, Instant::now() + HIGHLIGHT_BUDGET)
}

/// Like `markdown_to_html`; code blocks are syntax highlighted until `deadline`.
pub fn markdown_to_html_until(text: &str, deadline: Instant) -> (String, usize) {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_GFM;

    let mut events: Vec<Event> = Vec::new();
    // (lang, is_fenced, buffer) while inside a code block
    let mut code: Option<(String, bool, String)> = None;
    let mut meta: Option<String> = None;
    let mut diagrams = 0;
    let mut html_depth = TagDepth::default();
    let mut raw_html: Vec<usize> = Vec::new();

    for ev in Parser::new_ext(text, opts) {
        match ev {
            Event::Start(Tag::CodeBlock(kind)) => {
                let (lang, fenced) = match kind {
                    CodeBlockKind::Fenced(info) => (
                        info.split_whitespace().next().unwrap_or("").to_string(),
                        true,
                    ),
                    CodeBlockKind::Indented => (String::new(), false),
                };
                code = Some((lang, fenced, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                let (lang, fenced, src) = code.take().unwrap_or_default();
                let is_mermaid = lang.eq_ignore_ascii_case("mermaid")
                    || (fenced && lang.is_empty() && looks_like_mermaid(&src));
                let html = if is_mermaid {
                    diagrams += 1;
                    format!(
                        "<div class=\"diagram\"><pre class=\"mermaid\">{}</pre></div>\n",
                        esc(src.trim_end())
                    )
                } else if lang.is_empty() {
                    format!("<pre><code>{}</code></pre>\n", esc(&src))
                } else {
                    let cls: String = lang
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '+')
                        .collect();
                    let code = match syntax_for_token(&lang) {
                        Some(s) => highlight(&src, s, deadline).0,
                        None => esc(&src),
                    };
                    format!(
                        "<pre class=\"hl\"><code class=\"language-{cls}\">{code}</code></pre>\n"
                    )
                };
                events.push(Event::Html(html.into()));
            }
            Event::Text(t) if code.is_some() => code.as_mut().unwrap().2.push_str(&t),
            Event::Start(Tag::MetadataBlock(_)) => meta = Some(String::new()),
            Event::End(TagEnd::MetadataBlock(_)) => {
                let m = meta.take().unwrap_or_default();
                events.push(Event::Html(
                    format!(
                        "<pre class=\"frontmatter\"><code>{}</code></pre>\n",
                        esc(m.trim_end())
                    )
                    .into(),
                ));
            }
            Event::Text(t) if meta.is_some() => meta.as_mut().unwrap().push_str(&t),
            Event::Html(ref h) | Event::InlineHtml(ref h) => {
                html_depth.scan(h);
                raw_html.push(events.len());
                events.push(ev);
            }
            other => events.push(other),
        }
    }

    // Deeply nested raw HTML would stall the sanitiser; show it as text instead.
    if html_depth.max > MAX_HTML_DEPTH {
        for i in raw_html {
            if let Event::Html(h) | Event::InlineHtml(h) =
                std::mem::replace(&mut events[i], Event::SoftBreak)
            {
                events[i] = Event::Text(h);
            }
        }
    }

    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, flatten_deep_nesting(events).into_iter());
    (sanitize(&html), diagrams)
}

/// Blockquotes and lists nested deeper than this are flattened (their content
/// is kept, the extra levels are dropped). The sanitiser's HTML parser is
/// quadratic in nesting depth: 100k `>` characters took 30 s before this.
const MAX_NESTING: usize = 64;

/// Raw HTML nested deeper than this is shown as text (see `MAX_NESTING`).
const MAX_HTML_DEPTH: usize = 256;

/// Rough running nesting depth of raw HTML tags: good enough to spot
/// pathological input, not an HTML parser.
#[derive(Default)]
struct TagDepth {
    depth: usize,
    max: usize,
}

impl TagDepth {
    fn scan(&mut self, html: &str) {
        const VOID: &[&str] = &[
            "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source",
            "track", "wbr",
        ];
        let mut rest = html;
        while let Some(i) = rest.find('<') {
            rest = &rest[i + 1..];
            let end = rest.find('>').unwrap_or(rest.len());
            let tag = &rest[..end];
            if let Some(name) = tag.strip_prefix('/') {
                if !name.is_empty() {
                    self.depth = self.depth.saturating_sub(1);
                }
            } else if tag.starts_with(|c: char| c.is_ascii_alphabetic()) && !tag.ends_with('/') {
                let name: String = tag
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect::<String>()
                    .to_ascii_lowercase();
                if !VOID.contains(&name.as_str()) {
                    self.depth += 1;
                    self.max = self.max.max(self.depth);
                }
            }
        }
    }
}

fn flatten_deep_nesting(events: Vec<Event<'_>>) -> Vec<Event<'_>> {
    let is_container = |t: &Tag| matches!(t, Tag::BlockQuote(_) | Tag::List(_) | Tag::Item);
    let mut out = Vec::with_capacity(events.len());
    let mut kept: Vec<bool> = Vec::new(); // per open tag: was its Start emitted?
    let mut depth = 0;
    for ev in events {
        match ev {
            Event::Start(ref t) if is_container(t) => {
                let keep = depth < MAX_NESTING;
                kept.push(keep);
                if keep {
                    depth += 1;
                    out.push(ev);
                }
            }
            Event::Start(_) => {
                kept.push(true);
                out.push(ev);
            }
            Event::End(ref t) => {
                let is_c = matches!(t, TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item);
                if kept.pop().unwrap_or(true) {
                    if is_c {
                        depth -= 1;
                    }
                    out.push(ev);
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Cleans untrusted HTML (raw HTML in Markdown, notebook outputs). Classes are
/// allowed on a few tags so highlighted code and pandas tables keep their styling.
pub(crate) fn sanitize(html: &str) -> String {
    ammonia::Builder::default()
        .add_tag_attributes("span", &["class"])
        .add_tag_attributes("table", &["class"])
        .add_tag_attributes("pre", &["class"])
        .add_tag_attributes("code", &["class"])
        .add_tag_attributes("div", &["class"])
        .add_tags(&["input"])
        .add_tag_attributes("input", &["type", "checked", "disabled"])
        .add_tag_attributes("td", &["style"])
        .add_tag_attributes("th", &["style"])
        .clean(html)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_mermaid() {
        assert!(looks_like_mermaid("graph TD\nA-->B"));
        assert!(looks_like_mermaid(
            "%% comment\n\nsequenceDiagram\nA->>B: hi"
        ));
        assert!(looks_like_mermaid(
            "---\ntitle: x\n---\nflowchart LR\nA-->B"
        ));
        assert!(!looks_like_mermaid("# Heading\n\ntext"));
        assert!(!looks_like_mermaid("graphic design is my passion"));
    }

    #[test]
    fn strips_single_fence() {
        assert_eq!(
            strip_fence("```mermaid\ngraph TD\nA-->B\n```\n"),
            Some("graph TD\nA-->B\n")
        );
        assert_eq!(
            strip_fence("```\npie\n\"a\": 1\n```"),
            Some("pie\n\"a\": 1\n")
        );
        assert_eq!(strip_fence("```python\nx=1\n```"), None);
        assert_eq!(strip_fence("```\na\n```\ntext\n```\nb\n```"), None);
    }

    #[test]
    fn markdown_blocks() {
        let (h, n) = markdown_to_html(
            "# T\n\n```mermaid\ngraph TD\nA-->B\n```\n\n```\nflowchart LR\nX-->Y\n```\n\n```rust\nfn main(){}\n```\n\n<script>alert(1)</script>\n",
        );
        assert_eq!(n, 2);
        assert_eq!(h.matches("class=\"mermaid\"").count(), 2);
        assert!(h.contains("language-rust"));
        assert!(h.contains("hl-"), "fenced code not highlighted");
        assert!(!h.contains("<script"));
        assert!(h.contains("A--&gt;B"));
    }
}

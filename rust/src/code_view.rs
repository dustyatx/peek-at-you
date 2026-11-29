//! Source code: syntax highlighting with syntect, using the grammars bundled
//! by `two-face` (bat's set, which adds TypeScript, TOML, Swift, Kotlin,
//! Dockerfile and more to syntect's defaults).
//!
//! Highlighting emits CSS classes only (`hl-keyword`, `hl-string`, ...), never
//! colours. The colours come from the shared theme in `lib.rs`, so code follows
//! the same light/dark palette as every other view. The same highlighter is
//! used for Markdown code blocks and notebook cells.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use syntect::html::{ClassStyle, line_tokens_to_classed_spans};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use crate::{bytes, doc_page, esc, num, page, toolbar};

/// Read at most this much of a source file.
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Highlight at most this many bytes; the rest is shown plain.
const MAX_HIGHLIGHT_BYTES: usize = 1024 * 1024;
/// Files with a line longer than this (minified code) are shown plain:
/// regex grammars get very slow on huge lines.
const MAX_LINE: usize = 5_000;
/// Total time one page may spend highlighting before falling back to plain text.
pub(crate) const HIGHLIGHT_BUDGET: Duration = Duration::from_millis(1500);

const CLASS_STYLE: ClassStyle = ClassStyle::SpacedPrefixed { prefix: "hl-" };

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// The grammar for a file, from its name, extension or shebang line.
/// Returns `None` for plain text and unknown files.
pub fn syntax_for_path(path: &Path) -> Option<&'static SyntaxReference> {
    let ss = &*SYNTAXES;
    let name = path.file_name()?.to_string_lossy();
    let by_name = ss.find_syntax_by_extension(&name);
    let by_ext = || {
        let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
        let ext = match ext.as_str() {
            // The JavaScript grammar handles JSX and both module flavours.
            "jsx" | "cjs" | "mjs" => "js",
            e => e,
        };
        ss.find_syntax_by_extension(ext)
    };
    let by_first_line = || {
        let mut head = [0u8; 256];
        let n = std::fs::File::open(path)
            .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
            .unwrap_or(0);
        let head = String::from_utf8_lossy(&head[..n]);
        ss.find_syntax_by_first_line(head.lines().next().unwrap_or(""))
    };
    by_name
        .or_else(by_ext)
        .or_else(by_first_line)
        .filter(|s| s.name != "Plain Text")
}

/// The grammar for a Markdown fence tag or notebook language name ("rust", "py", "TypeScript").
pub fn syntax_for_token(token: &str) -> Option<&'static SyntaxReference> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    let ss = &*SYNTAXES;
    ss.find_syntax_by_token(token)
        .or_else(|| match token.to_ascii_lowercase().as_str() {
            "ts" | "typescript" => ss.find_syntax_by_extension("ts"),
            "tsx" => ss.find_syntax_by_extension("tsx"),
            "shell" | "sh" | "zsh" | "console" => ss.find_syntax_by_extension("sh"),
            "c++" => ss.find_syntax_by_extension("cpp"),
            "r" => ss.find_syntax_by_extension("R"),
            _ => None,
        })
        .filter(|s| s.name != "Plain Text")
}

/// Highlighted HTML for `src`: escaped text wrapped in classed `<span>`s.
/// Falls back to plain escaped text for whatever is left once `deadline`
/// passes, past `MAX_HIGHLIGHT_BYTES`, or when the grammar fails.
/// Returns the HTML and whether everything was highlighted.
pub fn highlight(src: &str, syntax: &SyntaxReference, deadline: Instant) -> (String, bool) {
    if src.lines().any(|l| l.len() > MAX_LINE) {
        return (esc(src), false);
    }
    let ss = &*SYNTAXES;
    let mut out = String::with_capacity(src.len() * 2);
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut open: isize = 0;
    let mut done = 0;
    let mut complete = true;
    for (i, line) in LinesWithEndings::from(src).enumerate() {
        if done >= MAX_HIGHLIGHT_BYTES || (i % 64 == 0 && Instant::now() >= deadline) {
            complete = false;
            break;
        }
        let Ok(ops) = state.parse_line(line, ss) else {
            complete = false;
            break;
        };
        let Ok((html, delta)) = line_tokens_to_classed_spans(line, &ops, CLASS_STYLE, &mut stack)
        else {
            complete = false;
            break;
        };
        out.push_str(&html);
        open += delta;
        done += line.len();
    }
    for _ in 0..open.max(0) {
        out.push_str("</span>");
    }
    if done < src.len() {
        out.push_str(&esc(&src[done..]));
    }
    (out, complete)
}

pub fn render(path: &Path) -> String {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let raw = match crate::read_prefix(path, MAX_BYTES) {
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
    if raw.iter().take(8192).any(|&b| b == 0) {
        return page(
            &file_name,
            "<div class=\"error\">This looks like a binary file, not source code.</div>",
        );
    }
    let mut text = String::from_utf8_lossy(&raw).into_owned();
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    let syntax = syntax_for_path(path);
    let lines = text.lines().count().max(1);

    let (code, complete) = match syntax {
        Some(s) => highlight(&text, s, Instant::now() + HIGHLIGHT_BUDGET),
        None => (esc(&text), true),
    };
    let lang = syntax.map(|s| s.name.as_str()).unwrap_or("Plain text");
    let meta = format!(
        "{lang} · {} line{} · {}",
        num(lines as u64),
        if lines == 1 { "" } else { "s" },
        bytes(size)
    );

    let mut body = toolbar("Highlighted", "Plain", false, true, &meta);
    if size > MAX_BYTES {
        let _ = write!(
            body,
            "<div class=\"note\">Showing the first {} of the file.</div>",
            bytes(MAX_BYTES)
        );
    }
    if syntax.is_some() && !complete {
        body.push_str("<div class=\"note\">The file is too large to highlight in full; the rest is shown as plain text.</div>");
    }
    let _ = write!(
        body,
        "<div id=\"view\">{}</div><pre id=\"text\" class=\"text\" hidden>{}</pre>",
        numbered(&code, lines),
        esc(&text)
    );
    doc_page(&file_name, &body)
}

/// Code block with a line-number gutter. `code` is already HTML.
pub(crate) fn numbered(code: &str, lines: usize) -> String {
    let mut gutter = String::with_capacity(lines * 6);
    for n in 1..=lines {
        let _ = writeln!(gutter, "{n}");
    }
    format!(
        "<div class=\"code\"><pre class=\"gutter\" aria-hidden=\"true\">{gutter}</pre><pre class=\"src hl\">{code}</pre></div>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn far() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    #[test]
    fn finds_common_languages() {
        for (file, want) in [
            ("main.rs", "Rust"),
            ("a.py", "Python"),
            ("a.ts", "TypeScript"),
            ("a.tsx", "TypeScriptReact"),
            ("a.js", "JavaScript"),
            ("A.java", "Java"),
            ("a.go", "Go"),
            ("a.swift", "Swift"),
            ("a.kt", "Kotlin"),
            ("Cargo.toml", "TOML"),
            ("a.sql", "SQL"),
            ("a.sh", "Bourne Again Shell (bash)"),
            ("a.cpp", "C++"),
            ("Dockerfile", "Dockerfile"),
        ] {
            let got = syntax_for_path(Path::new(file)).map(|s| s.name.as_str());
            assert!(
                got.is_some_and(|g| g.starts_with(want)),
                "{file}: got {got:?}, want {want}"
            );
        }
        assert!(syntax_for_path(Path::new("notes.txt")).is_none());

        // Every extension the app registers a code type for (App/Info.plist).
        let plist = include_str!("../../App/Info.plist");
        let mut checked = 0;
        for decl in plist.split("<string>local.peekatyou.").skip(1) {
            let not_code = ["ipynb", "mermaid", "jsonc", "jsonl", "sqlite"];
            if not_code.iter().any(|t| decl.starts_with(t)) {
                continue;
            }
            let decl = &decl[..decl.find("</dict>").unwrap()];
            let exts = decl
                .split("<key>public.filename-extension</key>")
                .nth(1)
                .unwrap();
            for ext in exts.split("<string>").skip(1) {
                let ext = &ext[..ext.find('<').unwrap()];
                assert!(
                    syntax_for_path(Path::new(&format!("x.{ext}"))).is_some()
                        || syntax_for_path(Path::new(ext)).is_some(),
                    "no grammar for .{ext}"
                );
                checked += 1;
            }
        }
        assert!(
            checked > 30,
            "only {checked} extensions found in Info.plist"
        );
        assert!(syntax_for_token("python").is_some());
        assert!(syntax_for_token("ts").is_some());
        assert!(syntax_for_token("no-such-lang").is_none());
    }

    #[test]
    fn highlights_with_classes_only() {
        let s = syntax_for_token("rust").unwrap();
        let (h, complete) = highlight("fn main() { let x = \"<b>\"; } // hi\n", s, far());
        assert!(complete);
        assert!(h.contains("hl-keyword") || h.contains("hl-storage"));
        assert!(h.contains("hl-string"));
        assert!(h.contains("hl-comment"));
        assert!(h.contains("&lt;b&gt;"));
        assert!(!h.contains("style="));
        assert_eq!(h.matches("<span").count(), h.matches("</span>").count());
    }

    #[test]
    fn deadline_falls_back_to_plain() {
        let s = syntax_for_token("python").unwrap();
        let src = "x = 1\n".repeat(1000);
        let (h, complete) = highlight(&src, s, Instant::now());
        assert!(!complete);
        assert_eq!(h, esc(&src));
    }

    #[test]
    fn unclosed_string_still_balanced() {
        let s = syntax_for_token("js").unwrap();
        let (h, _) = highlight("let a = `never closed\n  more\n", s, far());
        assert_eq!(h.matches("<span").count(), h.matches("</span>").count());
    }
}

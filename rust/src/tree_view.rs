//! JSON and YAML: a foldable tree plus a plain-text view, with a toolbar for
//! expand all / collapse all / tree-text toggle / copy (see `JS` in lib.rs).

use std::fmt::Write as _;
use std::path::Path;

use yaml_rust2::{Yaml, YamlLoader};

use crate::comments::{self, Comments, SEP};
use crate::{bytes, esc, num, page, toolbar, truncate};

/// Files above this size are shown as (truncated) text only.
const MAX_TREE_BYTES: u64 = 64 * 1024 * 1024;
/// Text view is cut off after this many bytes.
const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;
/// Stop emitting tree nodes after this many (keeps the page responsive).
const MAX_NODES: usize = 150_000;
/// Long string values are truncated in the tree (full text is in Text view).
const MAX_STR_CHARS: usize = 1_000;
/// Second-level nodes start open only if the root has at most this many children.
const AUTO_OPEN_CHILDREN: usize = 50;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Json,
    Yaml,
}

impl Format {
    fn label(self) -> &'static str {
        match self {
            Format::Json => "JSON",
            Format::Yaml => "YAML",
        }
    }
}

pub enum Node {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    /// Something that is neither a container nor a plain scalar (YAML alias, bad value).
    Other(String),
    Arr(Vec<Node>),
    Obj(Vec<(String, Node)>),
}

pub fn render(path: &Path, format: Format) -> String {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let raw = match read_prefix(
        path,
        if size > MAX_TREE_BYTES {
            MAX_TEXT_BYTES
        } else {
            usize::MAX
        },
    ) {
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

    // Parse (unless the file is too big for a tree).
    let mut notes = Comments::default();
    let parsed: Result<(Vec<Node>, Option<String>), String> = if size > MAX_TREE_BYTES {
        Err(format!(
            "File is {} — too large for the tree view. Showing the first {} as text.",
            bytes(size),
            bytes(MAX_TEXT_BYTES as u64)
        ))
    } else {
        match format {
            Format::Json => parse_json(&text, &mut notes),
            Format::Yaml => parse_yaml(&text, &mut notes),
        }
    };

    // Minified JSON is unreadable as text: show it pretty-printed instead.
    let (roots, error, display_text) = match parsed {
        Ok((roots, pretty)) => (roots, None, pretty.unwrap_or(text)),
        Err(e) => (Vec::new(), Some(e), text),
    };
    let display_text = match truncate_bytes(&display_text, MAX_TEXT_BYTES) {
        (t, true) => format!("{t}\n… (truncated)"),
        (t, false) => t.to_string(),
    };

    let comment_count = notes.count();
    let mut r = Renderer {
        out: String::new(),
        nodes: 0,
        quote_keys: format == Format::Json,
        hit_limit: false,
        notes,
    };
    let multi = roots.len() > 1;
    for (i, root) in roots.iter().enumerate() {
        let label = if multi {
            Some(format!("Document {}", i + 1))
        } else {
            None
        };
        r.node(
            label.as_deref().map(KeyKind::Label),
            root,
            0,
            roots.len(),
            &i.to_string(),
        );
    }
    if !roots.is_empty() {
        for c in r.notes.rest() {
            let _ = write!(r.out, "<div class=\"cm\">{}</div>", esc(&c));
        }
    }

    let tree_ok = error.is_none();
    let mut meta = format.label().to_string();
    if multi {
        let _ = write!(meta, " · {} documents", roots.len());
    }
    let _ = write!(meta, " · {}", bytes(size));
    if tree_ok {
        let _ = write!(meta, " · {} nodes", num(r.nodes as u64));
        if comment_count > 0 {
            let _ = write!(
                meta,
                " · {} comment{}",
                num(comment_count as u64),
                if comment_count == 1 { "" } else { "s" }
            );
        }
    }
    let mut body = toolbar("Tree", "Text", true, tree_ok, &meta);
    if let Some(e) = &error {
        let _ = write!(body, "<div class=\"error\">{}</div>", esc(e));
    }
    if r.hit_limit {
        let _ = write!(
            body,
            "<div class=\"note\">Tree shows the first {} nodes. Text view has the whole file.</div>",
            num(MAX_NODES as u64)
        );
    }
    let _ = write!(
        body,
        "<div id=\"view\" class=\"tree\"{}>{}</div><pre id=\"text\" class=\"text\"{}>{}</pre>",
        if tree_ok { "" } else { " hidden" },
        r.out,
        if tree_ok { " hidden" } else { "" },
        esc(&display_text)
    );
    if !tree_ok {
        // Start in text mode.
        body.push_str("<script>document.body.dataset.mode='text'</script>");
    }
    page(&file_name, &body)
}

fn read_prefix(path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    f.take(limit as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

fn truncate_bytes(s: &str, max: usize) -> (&str, bool) {
    if s.len() <= max {
        return (s, false);
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    (&s[..end], true)
}

// ---------- parsing ----------

fn parse_json(text: &str, notes: &mut Comments) -> Result<(Vec<Node>, Option<String>), String> {
    // JSONC / JSON5: comments are blanked out, then the rest is parsed as JSON,
    // or as YAML flow syntax when it has trailing commas or other JSON5 bits.
    if let Some((mut c, stripped)) = comments::json(text) {
        let root = match serde_json::from_str::<serde_json::Value>(&stripped) {
            Ok(v) => from_json(v),
            Err(e) => match YamlLoader::load_from_str(&stripped) {
                Ok(docs) if docs.len() == 1 => from_yaml(&docs[0]),
                _ => return Err(format!("Invalid JSON: {e}")),
            },
        };
        comments::locate(&stripped, &mut c);
        *notes = c;
        return Ok((vec![root], None));
    }
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("Invalid JSON: {e}"))?;
    let few_lines = text.trim_end().lines().count() <= 1 && text.len() > 120;
    let pretty = if few_lines {
        serde_json::to_string_pretty(&v).ok()
    } else {
        None
    };
    Ok((vec![from_json(v)], pretty))
}

fn from_json(v: serde_json::Value) -> Node {
    use serde_json::Value as V;
    match v {
        V::Null => Node::Null,
        V::Bool(b) => Node::Bool(b),
        V::Number(n) => Node::Num(n.to_string()),
        V::String(s) => Node::Str(s),
        V::Array(a) => Node::Arr(a.into_iter().map(from_json).collect()),
        V::Object(o) => Node::Obj(o.into_iter().map(|(k, v)| (k, from_json(v))).collect()),
    }
}

/// The YAML parser recurses once per nesting level, so absurdly deep block
/// YAML could overflow the stack. Deeper files are shown as text.
const MAX_YAML_DEPTH: usize = 2_000;

/// Upper bound on block-YAML nesting depth without parsing: every level needs
/// either more indentation or an inline indicator (`- `, `? `, `: `) on the
/// line. Flow nesting (`[[[`) is limited by the parser itself.
fn yaml_depth_bound(text: &str) -> usize {
    text.lines()
        .map(|line| {
            let indent = line.len() - line.trim_start().len();
            let b = line.as_bytes();
            let indicators = b
                .windows(2)
                .filter(|w| matches!(w, [b'-' | b'?' | b':', b' ' | b'\t']))
                .count();
            indent + indicators
        })
        .max()
        .unwrap_or(0)
}

fn parse_yaml(text: &str, notes: &mut Comments) -> Result<(Vec<Node>, Option<String>), String> {
    if yaml_depth_bound(text) > MAX_YAML_DEPTH {
        return Err(format!(
            "YAML is nested more than {MAX_YAML_DEPTH} levels deep — showing it as text."
        ));
    }
    let docs = YamlLoader::load_from_str(text).map_err(|e| format!("Invalid YAML: {e}"))?;
    let mut c = comments::yaml(text);
    if !c.is_empty() {
        comments::locate(text, &mut c);
        *notes = c;
    }
    Ok((docs.iter().map(from_yaml).collect(), None))
}

fn from_yaml(y: &Yaml) -> Node {
    match y {
        Yaml::Null => Node::Null,
        Yaml::Boolean(b) => Node::Bool(*b),
        Yaml::Integer(i) => Node::Num(i.to_string()),
        Yaml::Real(r) => Node::Num(r.clone()),
        Yaml::String(s) => Node::Str(s.clone()),
        Yaml::Array(a) => Node::Arr(a.iter().map(from_yaml).collect()),
        Yaml::Hash(h) => Node::Obj(h.iter().map(|(k, v)| (yaml_key(k), from_yaml(v))).collect()),
        Yaml::Alias(n) => Node::Other(format!("*alias{n}")),
        Yaml::BadValue => Node::Other("(bad value)".into()),
    }
}

fn yaml_key(k: &Yaml) -> String {
    match k {
        Yaml::String(s) | Yaml::Real(s) => s.clone(),
        Yaml::Integer(i) => i.to_string(),
        Yaml::Boolean(b) => b.to_string(),
        Yaml::Null => "~".into(),
        Yaml::Array(a) => format!(
            "[{}]",
            a.iter().map(yaml_key).collect::<Vec<_>>().join(", ")
        ),
        Yaml::Hash(h) => format!(
            "{{{}}}",
            h.iter()
                .map(|(k, v)| format!("{}: {}", yaml_key(k), yaml_key(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Yaml::Alias(n) => format!("*alias{n}"),
        Yaml::BadValue => "?".into(),
    }
}

// ---------- rendering ----------

#[derive(Clone, Copy)]
enum KeyKind<'a> {
    Key(&'a str),
    Index(usize),
    Label(&'a str),
}

struct Renderer {
    out: String,
    nodes: usize,
    quote_keys: bool,
    hit_limit: bool,
    notes: Comments,
}

impl Renderer {
    fn key(&mut self, key: Option<KeyKind>) {
        match key {
            None => {}
            Some(KeyKind::Key(k)) => {
                if self.quote_keys {
                    let _ = write!(
                        self.out,
                        "<span class=\"k\">\"{}\"</span><span class=\"p\">: </span>",
                        esc(k)
                    );
                } else {
                    let _ = write!(
                        self.out,
                        "<span class=\"k\">{}</span><span class=\"p\">: </span>",
                        esc(k)
                    );
                }
            }
            Some(KeyKind::Index(i)) => {
                let _ = write!(
                    self.out,
                    "<span class=\"i\">{i}</span><span class=\"p\">: </span>"
                );
            }
            Some(KeyKind::Label(l)) => {
                let _ = write!(
                    self.out,
                    "<span class=\"lbl\">{}</span><span class=\"p\"> </span>",
                    esc(l)
                );
            }
        }
    }

    /// `siblings` is the number of children of this node's parent (for auto-open).
    fn trailing(&mut self, c: Option<String>) {
        if let Some(c) = c {
            let _ = write!(self.out, "<span class=\"cm\">{}</span>", esc(&c));
        }
    }

    fn node(&mut self, key: Option<KeyKind>, n: &Node, depth: usize, siblings: usize, path: &str) {
        self.nodes += 1;
        let (before, after) = if self.notes.is_empty() {
            (Vec::new(), None)
        } else {
            self.notes.take(path)
        };
        for c in &before {
            let _ = write!(self.out, "<div class=\"cm\">{}</div>", esc(c));
        }
        let (open_b, close_b, count) = match n {
            Node::Arr(a) => ("[", "]", a.len()),
            Node::Obj(o) => ("{", "}", o.len()),
            _ => {
                self.out.push_str("<div class=\"l\">");
                self.key(key);
                self.scalar(n);
                self.trailing(after);
                self.out.push_str("</div>");
                return;
            }
        };
        if count == 0 {
            self.out.push_str("<div class=\"l\">");
            self.key(key);
            let _ = write!(self.out, "<span class=\"p\">{open_b}{close_b}</span>");
            self.trailing(after);
            self.out.push_str("</div>");
            return;
        }

        let open = depth == 0 || (depth == 1 && siblings <= AUTO_OPEN_CHILDREN);
        let unit = match (n, count) {
            (Node::Arr(_), 1) => "item",
            (Node::Arr(_), _) => "items",
            (_, 1) => "key",
            _ => "keys",
        };
        let _ = write!(
            self.out,
            "<details{}{}><summary>",
            if depth == 0 { " class=\"root\"" } else { "" },
            if open { " open" } else { "" }
        );
        self.key(key);
        let _ = write!(
            self.out,
            "<span class=\"p\">{open_b}</span><span class=\"ell\">…{close_b}</span><span class=\"c\">{} {unit}</span>",
            num(count as u64)
        );
        self.trailing(after);
        self.out.push_str("</summary><div class=\"ch\">");

        let mut emitted = 0;
        match n {
            Node::Arr(items) => {
                for (i, child) in items.iter().enumerate() {
                    if self.nodes >= MAX_NODES {
                        break;
                    }
                    let p = format!("{path}{SEP}{i}");
                    self.node(Some(KeyKind::Index(i)), child, depth + 1, count, &p);
                    emitted += 1;
                }
            }
            Node::Obj(entries) => {
                for (k, child) in entries {
                    if self.nodes >= MAX_NODES {
                        break;
                    }
                    let p = format!("{path}{SEP}{k}");
                    self.node(Some(KeyKind::Key(k)), child, depth + 1, count, &p);
                    emitted += 1;
                }
            }
            _ => unreachable!(),
        }
        if emitted < count {
            self.hit_limit = true;
            let _ = write!(
                self.out,
                "<div class=\"l more\">… {} more not shown</div>",
                num((count - emitted) as u64)
            );
        }
        let _ = write!(
            self.out,
            "</div><div class=\"end p\">{close_b}</div></details>"
        );
    }

    fn scalar(&mut self, n: &Node) {
        match n {
            Node::Null => self.out.push_str("<span class=\"v null\">null</span>"),
            Node::Bool(b) => {
                let _ = write!(self.out, "<span class=\"v bool\">{b}</span>");
            }
            Node::Num(s) => {
                let _ = write!(self.out, "<span class=\"v num\">{}</span>", esc(s));
            }
            Node::Str(s) => {
                let (shown, cut) = truncate(s, MAX_STR_CHARS);
                let _ = write!(
                    self.out,
                    "<span class=\"v str\">\"{}{}\"</span>",
                    esc(shown),
                    if cut { "…" } else { "" }
                );
            }
            Node::Other(s) => {
                let _ = write!(self.out, "<span class=\"v other\">{}</span>", esc(s));
            }
            Node::Arr(_) | Node::Obj(_) => unreachable!(),
        }
    }
}

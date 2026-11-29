//! Comments for the JSON/YAML tree. The value parsers drop comments, so they
//! are recovered separately:
//!
//! 1. A small scanner finds every comment and the line it is on (YAML `#`;
//!    JSONC/JSON5 `//`, `/* */` and `#`), skipping quoted strings and YAML
//!    block scalars.
//! 2. yaml-rust2's event parser gives the line of every key and list item,
//!    recorded by its path in the tree.
//!
//! While rendering, a node shows the comments directly above its line
//! (including blank-line-separated blocks) and the comment at the end of its
//! line. The root claims the header comments. Leftover comments at the end
//! of the file are shown after the tree.

use std::collections::{HashMap, HashSet};

use yaml_rust2::Event;
use yaml_rust2::parser::{MarkedEventReceiver, Parser};
use yaml_rust2::scanner::Marker;

/// Path separator; keys can contain anything printable.
pub const SEP: char = '\u{1f}';

#[derive(Default)]
pub struct Comments {
    /// Line (1-based) → comment text, including its marker (`# …`, `// …`).
    by_line: HashMap<usize, String>,
    /// Lines that hold only a comment.
    whole: HashSet<usize>,
    /// Lines with no content at all.
    blank: HashSet<usize>,
    /// Node path → line of its key (or list item / document start).
    lines: HashMap<String, usize>,
    claimed: HashSet<usize>,
}

impl Comments {
    pub fn is_empty(&self) -> bool {
        self.by_line.is_empty()
    }

    pub fn count(&self) -> usize {
        self.by_line.len()
    }

    /// Comments above `path`'s line and the one at its end, each claimed once.
    pub fn take(&mut self, path: &str) -> (Vec<String>, Option<String>) {
        let Some(&line) = self.lines.get(path) else {
            return (Vec::new(), None);
        };
        let mut before = Vec::new();
        let mut l = line;
        while l > 1 {
            l -= 1;
            if self.whole.contains(&l) {
                if self.claimed.insert(l) {
                    before.push(self.by_line[&l].clone());
                }
            } else if !self.blank.contains(&l) {
                break;
            }
        }
        before.reverse();
        let after = (!self.whole.contains(&line) && self.claimed.insert(line))
            .then(|| self.by_line.get(&line).cloned())
            .flatten();
        (before, after)
    }

    /// Comments no node claimed (usually the end of the file), in order.
    pub fn rest(&mut self) -> Vec<String> {
        let mut lines: Vec<usize> = self
            .by_line
            .keys()
            .filter(|l| !self.claimed.contains(l))
            .copied()
            .collect();
        lines.sort_unstable();
        self.claimed.extend(lines.iter().copied());
        lines.iter().map(|l| self.by_line[l].clone()).collect()
    }
}

/// Comments of a YAML file.
pub fn yaml(text: &str) -> Comments {
    let mut c = Comments::default();
    let mut block: Option<usize> = None; // indent of the line that opened a block scalar
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let indent = line.len() - line.trim_start().len();
        if line.trim().is_empty() {
            c.blank.insert(n);
            continue;
        }
        if let Some(b) = block {
            if indent > b {
                continue; // block scalar content: `#` is text
            }
            block = None;
        }
        let (content, comment) = split_yaml_comment(line);
        if let Some(cm) = comment {
            c.by_line.insert(n, cm.trim_end().to_string());
            if content.trim().is_empty() {
                c.whole.insert(n);
            }
        }
        let content = content.trim_end();
        let opens_block = content.rsplit([' ', ':', '-']).next().is_some_and(|t| {
            t.starts_with(['|', '>'])
                && t[1..]
                    .chars()
                    .all(|ch| ch == '+' || ch == '-' || ch.is_ascii_digit())
        });
        if opens_block {
            block = Some(indent);
        }
    }
    c
}

/// Splits a YAML line into content and `# comment`. A `#` starts a comment
/// at the start of the line or after whitespace, outside quotes.
fn split_yaml_comment(line: &str) -> (&str, Option<&str>) {
    let b = line.as_bytes();
    let mut dq = false;
    let mut sq = false;
    let mut i = 0;
    while i < b.len() {
        let ch = b[i];
        let prev = if i == 0 { b' ' } else { b[i - 1] };
        let token_start = matches!(prev, b' ' | b'\t' | b'[' | b'{' | b',' | b':' | b'-');
        match ch {
            b'\\' if dq => i += 1,
            b'"' if !sq && (dq || token_start) => dq = !dq,
            b'\'' if !dq && (sq || token_start) => {
                if sq && b.get(i + 1) == Some(&b'\'') {
                    i += 1; // '' is an escaped quote
                } else {
                    sq = !sq;
                }
            }
            b'#' if !dq && !sq && (i == 0 || matches!(prev, b' ' | b'\t')) => {
                return (&line[..i], Some(&line[i..]));
            }
            _ => {}
        }
        i += 1;
    }
    (line, None)
}

/// Comments of a JSONC/JSON5 file, and the text with them blanked out
/// (newlines kept, so line numbers still match). `None` when there are none.
pub fn json(text: &str) -> Option<(Comments, String)> {
    let mut c = Comments::default();
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    let mut line = 1;
    let mut in_str: Option<char> = None;
    let mut line_has_content = false;
    while let Some((_, ch)) = chars.next() {
        if let Some(q) = in_str {
            out.push(ch);
            if ch == '\\' {
                if let Some((_, e)) = chars.next() {
                    out.push(e);
                    if e == '\n' {
                        line += 1;
                    }
                }
            } else if ch == q {
                in_str = None;
            } else if ch == '\n' {
                line += 1;
            }
            continue;
        }
        let next = chars.peek().map(|&(_, n)| n);
        let start_line = line;
        let comment = match (ch, next) {
            ('/', Some('/')) | ('#', _) => {
                let mut s = String::from(ch);
                while let Some(&(_, n)) = chars.peek() {
                    if n == '\n' {
                        break;
                    }
                    s.push(n);
                    chars.next();
                }
                Some(s)
            }
            ('/', Some('*')) => {
                let mut s = String::from("/*");
                chars.next();
                let mut prev = ' ';
                for (_, n) in chars.by_ref() {
                    if n == '\n' {
                        line += 1;
                        out.push('\n');
                        // Continuation lines of a block comment: part of it.
                        c.blank.insert(line);
                    }
                    s.push(n);
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
                Some(s.split_whitespace().collect::<Vec<_>>().join(" "))
            }
            _ => None,
        };
        if let Some(s) = comment {
            let entry = c.by_line.entry(start_line).or_default();
            if !entry.is_empty() {
                entry.push(' ');
            }
            entry.push_str(s.trim_end());
            if !line_has_content {
                c.whole.insert(start_line);
            }
            // Blank the comment out, keeping the column count roughly intact.
            out.push(' ');
            if line > start_line {
                line_has_content = false;
            }
            continue;
        }
        match ch {
            '\n' => {
                if !line_has_content && !c.by_line.contains_key(&line) {
                    c.blank.insert(line);
                }
                line += 1;
                line_has_content = false;
            }
            '"' | '\'' => {
                in_str = Some(ch);
                line_has_content = true;
            }
            c if !c.is_whitespace() => line_has_content = true,
            _ => {}
        }
        out.push(ch);
    }
    if c.by_line.is_empty() {
        return None;
    }
    Some((c, out))
}

/// Records the line of every node, by path, using yaml-rust2's event parser
/// (JSON is YAML flow syntax, so this also works for JSONC once comments are
/// blanked out).
pub fn locate(text: &str, c: &mut Comments) {
    let mut r = Locator::default();
    // An invalid file has no tree to attach comments to.
    let _ = Parser::new_from_str(text).load(&mut r, true);
    c.lines = r.lines;
}

enum Frame {
    Map {
        path: String,
        key: Option<(String, usize)>,
    },
    Seq {
        path: String,
        idx: usize,
    },
    /// Inside a complex (non-scalar) mapping key: ignored.
    Skip(usize),
}

#[derive(Default)]
struct Locator {
    stack: Vec<Frame>,
    doc: usize,
    lines: HashMap<String, usize>,
}

impl Locator {
    /// Path and line for a node starting at `mark`, or `None` for a mapping key.
    fn place(&mut self, ev: &Event, mark: Marker) -> Option<(String, usize)> {
        match self.stack.last_mut() {
            None => Some((self.doc.to_string(), mark.line())),
            Some(Frame::Seq { path, idx }) => {
                let p = format!("{path}{SEP}{idx}");
                *idx += 1;
                Some((p, mark.line()))
            }
            Some(Frame::Map { path, key }) => match key.take() {
                Some((k, line)) => Some((format!("{path}{SEP}{k}"), line)),
                None => {
                    // This node is a key.
                    match ev {
                        Event::Scalar(v, ..) => *key = Some((v.clone(), mark.line())),
                        Event::Alias(_) => *key = Some(("*".into(), mark.line())),
                        _ => {
                            *key = Some(("?".into(), mark.line()));
                            self.stack.push(Frame::Skip(0));
                        }
                    }
                    None
                }
            },
            Some(Frame::Skip(_)) => None,
        }
    }
}

impl MarkedEventReceiver for Locator {
    fn on_event(&mut self, ev: Event, mark: Marker) {
        if let Some(Frame::Skip(depth)) = self.stack.last_mut() {
            match ev {
                Event::MappingStart(..) | Event::SequenceStart(..) => *depth += 1,
                Event::MappingEnd | Event::SequenceEnd => {
                    if *depth <= 1 {
                        self.stack.pop();
                    } else {
                        *depth -= 1;
                    }
                }
                _ => {}
            }
            return;
        }
        match ev {
            Event::DocumentEnd => {
                self.doc += 1;
                self.stack.clear();
            }
            Event::MappingEnd | Event::SequenceEnd => {
                self.stack.pop();
            }
            Event::Scalar(..) | Event::Alias(_) => {
                if let Some((path, line)) = self.place(&ev, mark) {
                    self.lines.entry(path).or_insert(line);
                }
            }
            Event::MappingStart(..) | Event::SequenceStart(..) => {
                if let Some((path, line)) = self.place(&ev, mark) {
                    self.lines.entry(path.clone()).or_insert(line);
                    self.stack.push(if matches!(ev, Event::MappingStart(..)) {
                        Frame::Map { path, key: None }
                    } else {
                        Frame::Seq { path, idx: 0 }
                    });
                } else if let Some(Frame::Skip(d)) = self.stack.last_mut() {
                    *d = 1;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_lines_and_comments() {
        let text = "# header one\n# header two\ntraining:\n  steps: 8   # why 8\n  url: \"http://x#y\" # real\n  note: 'it''s # not'\n\n  # about lora\n  lora: 1\nblock: |\n  # text, not a comment\n  more\nlist:\n  - a  # first\n  - b\n# tail\n";
        let mut c = yaml(text);
        locate(text, &mut c);
        let p = |s: &str| format!("0{}", s.replace('/', &SEP.to_string()));
        assert_eq!(
            c.take("0"),
            (vec!["# header one".into(), "# header two".into()], None)
        );
        assert_eq!(c.take(&p("/training")), (vec![], None));
        assert_eq!(
            c.take(&p("/training/steps")),
            (vec![], Some("# why 8".into()))
        );
        assert_eq!(c.take(&p("/training/url")), (vec![], Some("# real".into())));
        assert_eq!(c.take(&p("/training/note")), (vec![], None));
        assert_eq!(
            c.take(&p("/training/lora")),
            (vec!["# about lora".into()], None)
        );
        assert_eq!(c.take(&p("/block")), (vec![], None));
        assert_eq!(c.take(&p("/list/0")), (vec![], Some("# first".into())));
        assert_eq!(c.rest(), vec!["# tail".to_string()]);
    }

    #[test]
    fn jsonc_comments() {
        let text = "// settings\n{\n  /* block\n     comment */\n  \"a\": 1, // one\n  \"url\": \"http://x // y\",\n  \"b\": [\n    2, # two\n  ],\n}\n";
        let (mut c, stripped) = json(text).unwrap();
        assert!(!stripped.contains("//  "));
        assert!(stripped.contains("\"http://x // y\""));
        assert_eq!(stripped.lines().count(), text.lines().count());
        locate(&stripped, &mut c);
        let p = |s: &str| format!("0{}", s.replace('/', &SEP.to_string()));
        assert_eq!(c.take("0"), (vec!["// settings".into()], None));
        assert_eq!(
            c.take(&p("/a")),
            (vec!["/* block comment */".into()], Some("// one".into()))
        );
        assert_eq!(c.take(&p("/url")), (vec![], None));
        assert_eq!(c.take(&p("/b/0")), (vec![], Some("# two".into())));
        assert!(json("{\"a\": \"no // comments\"}").is_none());
    }
}

//! Malformed, truncated and pathologically nested inputs must render *something*
//! without crashing. Each case runs on a thread with a 512 KB stack, the size of
//! the GCD background threads the Quick Look extension renders on, so unbounded
//! recursion shows up here as a stack overflow instead of a crash in Finder.

use std::io::Write;
use std::path::Path;

const STACK: usize = 512 * 1024;

fn render_bytes(name: &str, bytes: &[u8]) -> String {
    let dir = std::env::temp_dir().join(format!("preview_core_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::File::create(&path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
    let html = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || preview_core::render_file(&path))
        .unwrap()
        .join()
        .expect("render panicked");
    assert!(html.contains("<html"), "{name}: not an HTML page");
    html
}

fn nested(open: &str, close: &str, depth: usize) -> Vec<u8> {
    format!("{}{}", open.repeat(depth), close.repeat(depth)).into_bytes()
}

#[test]
fn deep_json_arrays() {
    render_bytes("deep.json", &nested("[", "]", 100_000));
}

#[test]
fn deep_json_objects() {
    render_bytes("deep_obj.json", &nested("{\"a\":", "}", 100_000));
}

#[test]
fn deep_yaml_flow() {
    render_bytes("deep_flow.yaml", &nested("[", "]", 100_000));
}

#[test]
fn deep_yaml_block() {
    let mut s = String::new();
    for i in 0..5_000 {
        s.push_str(&" ".repeat(i));
        s.push_str("k:\n");
    }
    render_bytes("deep_block.yaml", s.as_bytes());
}

#[test]
fn deep_markdown_quotes() {
    render_bytes("quotes.md", ">".repeat(100_000).as_bytes());
}

#[test]
fn deep_markdown_lists() {
    let mut s = String::new();
    for i in 0..5_000 {
        s.push_str(&"  ".repeat(i));
        s.push_str("- x\n");
    }
    render_bytes("lists.md", s.as_bytes());
}

#[test]
fn deep_yaml_compact_sequences() {
    render_bytes("dash.yaml", ("- ".repeat(100_000) + "x\n").as_bytes());
}

#[test]
fn deep_raw_html_in_markdown() {
    render_bytes("divs.md", "<div>".repeat(100_000).as_bytes());
}

#[test]
fn empty_files() {
    for name in ["e.json", "e.yaml", "e.md", "e.mmd", "e.parquet", "e.bin"] {
        render_bytes(name, b"");
    }
}

#[test]
fn invalid_utf8() {
    let junk = [0xff, 0xfe, b'{', 0xc3, 0x28, b'}', 0x80];
    for name in ["u.json", "u.yaml", "u.md", "u.mmd"] {
        render_bytes(name, &junk);
    }
}

#[test]
fn garbage_parquet() {
    render_bytes("junk.parquet", b"PAR1 this is not really parquet PAR1");
}

#[test]
fn truncated_parquet() {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/mixed_types.parquet");
    let bytes = std::fs::read(sample).unwrap();
    // Cut at several points: inside data pages, inside the footer, and just before the magic.
    for cut in [8, bytes.len() / 2, bytes.len() - 100, bytes.len() - 5] {
        render_bytes(&format!("cut_{cut}.parquet"), &bytes[..cut]);
    }
    // Corrupt the footer length.
    let mut bad = bytes.clone();
    let n = bad.len();
    bad[n - 8..n - 4].copy_from_slice(&u32::MAX.to_le_bytes());
    render_bytes("bad_footer.parquet", &bad);
    // Flip bytes in the middle (data pages).
    let mut flipped = bytes;
    let mid = flipped.len() / 3;
    for b in &mut flipped[mid..mid + 4096] {
        *b = !*b;
    }
    render_bytes("flipped.parquet", &flipped);
}

#[test]
fn hostile_markdown_html_is_sanitised() {
    let html = render_bytes(
        "xss.md",
        b"<script>alert(1)</script>\n<img src=x onerror=alert(1)>\n[a](javascript:alert(1))\n",
    );
    // Only the rendered article; the escaped Source view legitimately contains the text.
    let body = html
        .split("<article")
        .nth(1)
        .unwrap()
        .split("</article>")
        .next()
        .unwrap();
    assert!(!body.contains("alert(1)</script>"));
    assert!(!body.contains("onerror"));
    assert!(!body.contains("href=\"javascript"));
}

#[test]
fn notebook_not_json() {
    let h = render_bytes("broken.ipynb", b"{\"cells\": [");
    assert!(h.contains("class=\"error\""));
}

#[test]
fn notebook_deep_json() {
    render_bytes("deep.ipynb", &nested("[", "]", 100_000));
}

#[test]
fn notebook_wrong_shapes() {
    render_bytes(
        "shapes.ipynb",
        br#"{"cells":[1,"x",{"cell_type":"code","source":7,"outputs":{"a":1}},{"cell_type":"code","outputs":[{"output_type":"display_data","data":[]}]}],"metadata":[]}"#,
    );
}

#[test]
fn code_minified_line() {
    let mut s = b"var a=".to_vec();
    s.extend("1+".repeat(500_000).as_bytes());
    let h = render_bytes("min.js", &s);
    assert!(
        !h.contains("<span class=\"hl-"),
        "huge lines should not be highlighted"
    );
}

#[test]
fn code_unterminated_everything() {
    render_bytes(
        "open.py",
        "\"\"\"\n(((\n[[[\n'''\n".repeat(20_000).as_bytes(),
    );
    render_bytes("open.rs", "/* /* r#\"\n".repeat(50_000).as_bytes());
}

#[test]
fn code_binary_with_code_extension() {
    let h = render_bytes("bin.rs", &[0u8, 159, 146, 150, 0, 1, 2]);
    assert!(h.contains("binary"));
}

#[test]
fn markdown_many_code_blocks() {
    let s = "```python\nx = [1, 2, 3]\n```\n".repeat(20_000);
    render_bytes("blocks.md", s.as_bytes());
}

#[test]
fn ts_typescript_vs_video() {
    let h = render_bytes("app.ts", b"export const x: number = 1;\n");
    assert!(h.contains("TypeScript"));
    let mut video = Vec::new();
    for _ in 0..4 {
        let mut packet = vec![0u8; 188];
        packet[0] = 0x47;
        video.extend(packet);
    }
    let h = render_bytes("clip.ts", &video);
    assert!(h.contains("MPEG-2 transport stream video"));
    let mut m2ts = Vec::new();
    for _ in 0..4 {
        let mut packet = vec![0u8; 192];
        packet[4] = 0x47;
        m2ts.extend(packet);
    }
    let h = render_bytes("clip.m2ts", &m2ts);
    assert!(h.contains("MPEG-2 transport stream video"));
    // A TypeScript file that happens to start with 'G' is still code.
    let h = render_bytes("g.ts", b"G\n".repeat(400).as_slice());
    assert!(!h.contains("transport stream"));
}

#[test]
fn jsonc_deep_with_comment() {
    let mut s = b"// c\n".to_vec();
    s.extend(nested("[", "]", 100_000));
    render_bytes("deep.jsonc", &s);
}

#[test]
fn jsonc_unterminated() {
    render_bytes("open.jsonc", b"{\"a\": 1 /* never closed");
    render_bytes("str.jsonc", b"// x\n{\"a\": \"never closed");
}

#[test]
fn many_comments() {
    let mut s = String::new();
    for i in 0..50_000 {
        s.push_str(&format!("# c{i}\nk{i}: {i} # t\n"));
    }
    render_bytes("comments.yaml", s.as_bytes());
}

#[test]
fn rows_binary_and_long_lines() {
    let junk: Vec<u8> = (0..200_000u32).map(|i| (i * 7919 % 251) as u8).collect();
    render_bytes("junk.tsv", &junk);
    render_bytes("junk.jsonl", &junk);
    render_bytes(
        "long.jsonl",
        format!("{{\"a\": \"{}\"}}\n", "x".repeat(10_000_000)).as_bytes(),
    );
    render_bytes(
        "long.tsv",
        format!("a\tb\n{}\t1\n", "y".repeat(10_000_000)).as_bytes(),
    );
    render_bytes("wide.tsv", vec!["c"; 50_000].join("\t").as_bytes());
}

#[test]
fn sqlite_corrupt() {
    let mut db = b"SQLite format 3\0".to_vec();
    db.extend((0..8192u32).map(|i| (i * 31 % 256) as u8));
    render_bytes("corrupt.sqlite", &db);
    render_bytes("short.db", b"SQLite format 3\0");
}

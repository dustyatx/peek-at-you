//! Command-line test harness:
//!   previewhtml [--mermaid-src <url-or-path>] <file> > preview.html
//!
//! The Quick Look extension injects mermaid.js itself; for browser testing,
//! `--mermaid-src` adds a `<script src=…>` tag pointing at a copy of it.
use std::path::Path;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // previewhtml --rows <file> '<request json>': answer a table paging request.
    if args.first().map(String::as_str) == Some("--rows") && args.len() == 3 {
        print!(
            "{}",
            preview_core::rows_view::rows_request(Path::new(&args[1]), &args[2])
        );
        return;
    }
    let mut mermaid_src = None;
    if let Some(i) = args.iter().position(|a| a == "--mermaid-src") {
        if i + 1 < args.len() {
            mermaid_src = Some(args.remove(i + 1));
        }
        args.remove(i);
    }
    let Some(path) = args.first() else {
        eprintln!("usage: previewhtml [--mermaid-src <url>] <file.parquet|json|yaml|md|mmd>");
        std::process::exit(2);
    };
    let mut html = preview_core::render_file(Path::new(path));
    if let Some(src) = mermaid_src {
        html = html.replacen(
            "</head>",
            &format!("<script src=\"{src}\"></script></head>"),
            1,
        );
    }
    print!("{html}");
}

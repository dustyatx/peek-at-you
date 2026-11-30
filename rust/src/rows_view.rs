//! Row files: TSV/CSV and JSON Lines, in the same table view as Parquet.
//!
//! Range reading: the page starts with the first rows, and the extension
//! fetches more on demand through `rows_request` (scrolling, jumping to any
//! position, the end). Each request reads only a few megabytes at a byte
//! offset, re-synchronised to the next line start, so huge files open
//! instantly and any part of them is reachable without reading the rest.
//! Row numbers are exact from the start of the file; after a jump they are
//! estimated from the average row size (shown with ≈).

use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::{Value, json};

use crate::{bytes, esc, num, page};

/// Rows per page / request.
pub const CHUNK_ROWS: usize = 500;
/// Bytes read per request, at most (plus the record that crosses it).
const CHUNK_BYTES: u64 = 4 * 1024 * 1024;
/// Bytes read from the end of the file for "End".
const TAIL_BYTES: u64 = 2 * 1024 * 1024;
/// Columns shown, at most.
const MAX_COLS: usize = 200;
/// Characters kept per cell (the page shortens them further for display).
const MAX_CELL: usize = 4_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Tsv,
    Csv,
    Jsonl,
}

impl Source {
    fn label(self) -> &'static str {
        match self {
            Source::Tsv => "TSV",
            Source::Csv => "CSV",
            Source::Jsonl => "JSON Lines",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Source::Tsv => "tsv",
            Source::Csv => "csv",
            Source::Jsonl => "jsonl",
        }
    }
    fn from_id(s: &str) -> Option<Source> {
        match s {
            "tsv" => Some(Source::Tsv),
            "csv" => Some(Source::Csv),
            "jsonl" => Some(Source::Jsonl),
            _ => None,
        }
    }
}

pub type Cell = Option<String>;

#[derive(Debug, Default)]
pub struct Chunk {
    pub rows: Vec<Vec<Cell>>,
    /// Byte offset of the first row returned.
    pub start: u64,
    /// Byte offset to continue from.
    pub next: u64,
    pub eof: bool,
}

// ---------- reading ----------

fn open_at(path: &Path, offset: u64, resync: bool) -> std::io::Result<(BufReader<File>, u64)> {
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(offset))?;
    let mut r = BufReader::with_capacity(256 * 1024, f);
    let mut start = offset;
    if resync && offset > 0 {
        // Continue from the start of the next line.
        let mut skipped = Vec::new();
        start += (&mut r).take(CHUNK_BYTES).read_until(b'\n', &mut skipped)? as u64;
    }
    Ok((r, start))
}

/// Header row of a delimited file.
fn read_header(path: &Path, src: Source) -> std::io::Result<(Vec<String>, u64)> {
    let (r, _) = open_at(path, 0, false)?;
    let mut rdr = csv_reader(src, r.take(CHUNK_BYTES));
    let mut rec = csv::ByteRecord::new();
    if rdr.read_byte_record(&mut rec).unwrap_or(false) {
        let names = rec
            .iter()
            .take(MAX_COLS)
            .enumerate()
            .map(|(i, f)| {
                let s = String::from_utf8_lossy(f)
                    .trim()
                    .trim_start_matches('\u{feff}')
                    .to_string();
                if s.is_empty() {
                    format!("column {}", i + 1)
                } else {
                    s
                }
            })
            .collect();
        Ok((names, rdr.position().byte()))
    } else {
        Ok((Vec::new(), 0))
    }
}

fn csv_reader<R: Read>(src: Source, r: R) -> csv::Reader<R> {
    csv::ReaderBuilder::new()
        .delimiter(if src == Source::Csv { b',' } else { b'\t' })
        .has_headers(false)
        .flexible(true)
        // TSV is usually unquoted; a stray quote must not swallow the file.
        .quoting(src == Source::Csv)
        .from_reader(r)
}

/// Rows starting at byte `offset` (re-synchronised to a line start).
/// `header_end` is where data starts (rows before it are the header).
/// With `resync`, `offset` may be anywhere and reading starts at the next line;
/// without it, `offset` must be the start of a record.
fn read_delimited(
    path: &Path,
    src: Source,
    offset: u64,
    header_end: u64,
    max_rows: usize,
    resync: bool,
) -> std::io::Result<Chunk> {
    let size = std::fs::metadata(path)?.len();
    let offset = offset.max(header_end).min(size);
    let (r, start) = open_at(path, offset, resync && offset > header_end)?;
    let mut rdr = csv_reader(src, r.take(CHUNK_BYTES * 2));
    let mut rec = csv::ByteRecord::new();
    let mut c = Chunk {
        start,
        next: start,
        ..Chunk::default()
    };
    loop {
        let pos = rdr.position().byte();
        if c.rows.len() >= max_rows || pos >= CHUNK_BYTES {
            c.next = start + pos;
            break;
        }
        match rdr.read_byte_record(&mut rec) {
            Ok(true) => c.rows.push(
                rec.iter()
                    .take(MAX_COLS)
                    .map(|f| Some(cell_text(&String::from_utf8_lossy(f))))
                    .collect(),
            ),
            _ => {
                c.next = start + rdr.position().byte();
                break;
            }
        }
    }
    c.eof = c.next >= size;
    Ok(c)
}

fn cell_text(s: &str) -> String {
    match s.char_indices().nth(MAX_CELL) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// JSON Lines rows starting at byte `offset`. Values are laid out by
/// `columns`; keys not in `columns` go to a final "…" column as JSON.
fn read_jsonl(
    path: &Path,
    offset: u64,
    columns: &[String],
    max_rows: usize,
    resync: bool,
) -> std::io::Result<(Chunk, Vec<Value>)> {
    let size = std::fs::metadata(path)?.len();
    let offset = offset.min(size);
    let (mut r, start) = open_at(path, offset, resync && offset > 0)?;
    let mut c = Chunk {
        start,
        next: start,
        ..Chunk::default()
    };
    let mut values = Vec::new();
    let mut pos = start;
    let mut line = Vec::new();
    while c.rows.len() < max_rows && pos - start < CHUNK_BYTES {
        line.clear();
        let n = (&mut r).take(CHUNK_BYTES).read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        pos += n as u64;
        let text = String::from_utf8_lossy(&line);
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(text)
            .unwrap_or_else(|e| json!({ "⚠ invalid JSON": format!("{e}: {}", cell_text(text)) }));
        c.rows.push(jsonl_cells(&v, columns));
        values.push(v);
    }
    c.next = pos;
    c.eof = pos >= size;
    Ok((c, values))
}

fn jsonl_cells(v: &Value, columns: &[String]) -> Vec<Cell> {
    let text = |v: &Value| match v {
        Value::Null => None,
        Value::String(s) => Some(cell_text(s)),
        other => Some(cell_text(&other.to_string())),
    };
    match v {
        Value::Object(o) => {
            let mut cells: Vec<Cell> = columns
                .iter()
                .map(|k| {
                    if k == "…" {
                        None
                    } else {
                        o.get(k).and_then(text)
                    }
                })
                .collect();
            if columns.last().is_some_and(|k| k == "…") {
                let rest: serde_json::Map<String, Value> = o
                    .iter()
                    .filter(|(k, _)| !columns.contains(k))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if let Some(last) = cells.last_mut() {
                    *last = (!rest.is_empty()).then(|| cell_text(&Value::Object(rest).to_string()));
                }
            }
            cells
        }
        // A line that isn't an object: shown in the first column.
        other => {
            let mut cells = vec![None; columns.len().max(1)];
            cells[0] = text(other);
            cells
        }
    }
}

/// Columns for JSON Lines: keys in order of first appearance.
fn jsonl_columns(values: &[Value]) -> Vec<String> {
    let mut cols: Vec<String> = Vec::new();
    let mut overflow = false;
    for v in values {
        match v {
            Value::Object(o) => {
                for k in o.keys() {
                    if !cols.contains(k) {
                        if cols.len() < MAX_COLS {
                            cols.push(k.clone());
                        } else {
                            overflow = true;
                        }
                    }
                }
            }
            _ => {
                if cols.is_empty() {
                    cols.push("value".into());
                }
            }
        }
    }
    if cols.is_empty() {
        cols.push("value".into());
    }
    // Keys that only show up later (or past the column limit) land here.
    let _ = overflow;
    cols.push("…".into());
    cols
}

/// Last rows of the file, for "End".
fn read_tail(
    path: &Path,
    src: Source,
    header_end: u64,
    columns: &[String],
) -> std::io::Result<Chunk> {
    let size = std::fs::metadata(path)?.len();
    let from = size.saturating_sub(TAIL_BYTES).max(header_end);
    let read = |pos: u64, resync: bool| match src {
        Source::Jsonl => read_jsonl(path, pos, columns, usize::MAX, resync).map(|r| r.0),
        _ => read_delimited(path, src, pos, header_end, usize::MAX, resync),
    };
    // Read forward to the end, keeping the last CHUNK_ROWS rows.
    let mut all = read(from, true)?;
    let mut total = all.rows.len();
    while !all.eof && all.next > all.start {
        let c = read(all.next, false)?;
        if c.rows.is_empty() {
            break;
        }
        total += c.rows.len();
        all.rows.extend(c.rows);
        all.next = c.next;
        all.eof = c.eof;
        let skip = all.rows.len().saturating_sub(CHUNK_ROWS);
        all.rows.drain(..skip);
    }
    let skip = all.rows.len().saturating_sub(CHUNK_ROWS);
    all.rows.drain(..skip);
    // Where the kept rows start, estimated from the bytes per row read here.
    let per_row = (size - all.start) as f64 / total.max(1) as f64;
    all.start = size.saturating_sub((per_row * all.rows.len() as f64) as u64);
    all.next = size;
    all.eof = true;
    Ok(all)
}

// ---------- requests from the page ----------

/// Handles a JSON request from the page's table (`{"kind","op","offset","columns","avg","header_end"}`)
/// and returns a JSON chunk (`{"rows","start","next","eof","first_row","exact"}`).
pub fn rows_request(path: &Path, request: &str) -> String {
    let req: Value = serde_json::from_str(request).unwrap_or(Value::Null);
    let kind = req["kind"].as_str().unwrap_or("");
    if kind == "sqlite" {
        return crate::sqlite_view::rows_request(path, &req);
    }
    let Some(src) = Source::from_id(kind) else {
        return json!({ "error": "unknown kind" }).to_string();
    };
    let op = req["op"].as_str().unwrap_or("next");
    let offset = req["offset"].as_u64().unwrap_or(0);
    let header_end = req["header_end"].as_u64().unwrap_or(0);
    let avg = req["avg"].as_f64().unwrap_or(0.0).max(1.0);
    let columns: Vec<String> = req["columns"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let result = match (op, src) {
        ("end", _) => read_tail(path, src, header_end, &columns),
        // Continue from a known record start / jump anywhere (re-synchronised).
        (op, Source::Jsonl) => {
            read_jsonl(path, offset, &columns, CHUNK_ROWS, op != "next").map(|r| r.0)
        }
        (op, _) => read_delimited(path, src, offset, header_end, CHUNK_ROWS, op != "next"),
    };
    match result {
        Ok(c) => {
            let exact = c.start <= header_end;
            let first_row = if exact {
                1
            } else {
                ((c.start - header_end) as f64 / avg).round() as u64 + 1
            };
            json!({
                "rows": c.rows,
                "start": c.start,
                "next": c.next,
                "eof": c.eof,
                "first_row": first_row,
                "exact": exact,
            })
            .to_string()
        }
        Err(e) => json!({ "error": e.to_string() }).to_string(),
    }
}

// ---------- page ----------

pub fn render(path: &Path, src: Source) -> String {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let err = |e: std::io::Error| {
        page(
            &file_name,
            &format!(
                "<div class=\"error\">Cannot open file: {}</div>",
                esc(&e.to_string())
            ),
        )
    };
    let (columns, header_end, chunk) = match src {
        Source::Jsonl => {
            // Columns come from the first rows; read them once to learn the keys.
            let (_, values) = match read_jsonl(path, 0, &[], CHUNK_ROWS, false) {
                Ok(r) => r,
                Err(e) => return err(e),
            };
            let cols = jsonl_columns(&values);
            let (chunk, _) = match read_jsonl(path, 0, &cols, CHUNK_ROWS, false) {
                Ok(r) => r,
                Err(e) => return err(e),
            };
            (cols, 0, chunk)
        }
        _ => {
            let (cols, header_end) = match read_header(path, src) {
                Ok(h) => h,
                Err(e) => return err(e),
            };
            match read_delimited(path, src, header_end, header_end, CHUNK_ROWS, false) {
                Ok(c) => (cols, header_end, c),
                Err(e) => return err(e),
            }
        }
    };
    let width = chunk.rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut columns = columns;
    while columns.len() < width.min(MAX_COLS) {
        columns.push(format!("column {}", columns.len() + 1));
    }
    let types = infer_types(&chunk.rows, columns.len(), src);

    let shown = chunk.rows.len() as u64;
    let avg = average_row_bytes(path, src, &chunk, header_end, size, &columns);
    let total = if chunk.eof {
        (shown, true)
    } else {
        (((size - header_end) as f64 / avg).round() as u64, false)
    };

    let mut body = String::new();
    body.push_str("<div class=\"stats\">");
    stat(&mut body, "Format", src.label());
    stat(&mut body, "File size", &bytes(size));
    stat(
        &mut body,
        "Columns",
        &num(columns
            .len()
            .saturating_sub((src == Source::Jsonl) as usize) as u64),
    );
    stat(
        &mut body,
        "Rows",
        &if total.1 {
            num(total.0)
        } else {
            format!("≈ {}", num(total.0))
        },
    );
    body.push_str("</div>");

    table_section(&mut body, &columns, &types, &chunk.rows, 1, total, "");

    let cfg = json!({
        "kind": src.id(),
        "size": size,
        "header_end": header_end,
        "next": chunk.next,
        "eof": chunk.eof,
        "avg": avg,
        "columns": columns,
        "nums": types.iter().map(|t| is_numeric(t)).collect::<Vec<_>>(),
        "total": total.0,
        "exact_total": total.1,
        "shown": shown,
    });
    push_config(&mut body, &cfg);
    page(&file_name, &body)
}

/// Bytes per row, for estimating row counts and row numbers. Rows at the
/// start are often shorter (small ids), so unless the first page is the whole
/// file, a page from the middle and one from the end are sampled too.
fn average_row_bytes(
    path: &Path,
    src: Source,
    first: &Chunk,
    header_end: u64,
    size: u64,
    columns: &[String],
) -> f64 {
    let mut bytes = first.next.saturating_sub(first.start);
    let mut rows = first.rows.len() as u64;
    if !first.eof {
        for at in [size / 2, size.saturating_sub(TAIL_BYTES)] {
            let c = match src {
                Source::Jsonl => read_jsonl(path, at, columns, CHUNK_ROWS, true).map(|r| r.0),
                _ => read_delimited(path, src, at, header_end, CHUNK_ROWS, true),
            };
            if let Ok(c) = c {
                bytes += c.next.saturating_sub(c.start);
                rows += c.rows.len() as u64;
            }
        }
    }
    if rows == 0 {
        1.0
    } else {
        bytes as f64 / rows as f64
    }
}

pub(crate) fn stat(out: &mut String, label: &str, value: &str) {
    let _ = write!(
        out,
        "<div class=\"stat\"><div class=\"label\">{}</div><div class=\"value\">{}</div></div>",
        esc(label),
        esc(value)
    );
}

pub(crate) fn is_numeric(t: &str) -> bool {
    matches!(
        t,
        "int" | "float" | "number" | "INTEGER" | "REAL" | "NUMERIC"
    ) || t.contains("INT")
        || t.contains("REAL")
        || t.contains("FLOA")
        || t.contains("DOUB")
}

fn infer_types(rows: &[Vec<Cell>], cols: usize, src: Source) -> Vec<String> {
    (0..cols)
        .map(|c| {
            let mut kind: Option<&str> = None;
            for r in rows {
                let Some(Some(v)) = r.get(c) else { continue };
                let v = v.trim();
                if v.is_empty() {
                    continue;
                }
                let k = if v.parse::<i64>().is_ok() {
                    "int"
                } else if v.parse::<f64>().is_ok() {
                    "float"
                } else if matches!(v, "true" | "false" | "TRUE" | "FALSE" | "True" | "False") {
                    "bool"
                } else if src == Source::Jsonl && (v.starts_with('{') || v.starts_with('[')) {
                    "json"
                } else {
                    "text"
                };
                kind = Some(match (kind, k) {
                    (None, k) => k,
                    (Some(a), b) if a == b => a,
                    (Some("int"), "float") | (Some("float"), "int") => "float",
                    _ => "text",
                });
                if kind == Some("text") {
                    break;
                }
            }
            kind.unwrap_or("empty").to_string()
        })
        .collect()
}

/// The data table (same markup as Parquet's) with the paging controls.
/// `extra_head` goes into the section heading (SQLite's table picker).
pub(crate) fn table_section(
    out: &mut String,
    columns: &[String],
    types: &[String],
    rows: &[Vec<Cell>],
    first_row: u64,
    total: (u64, bool),
    extra_head: &str,
) {
    let last = first_row + rows.len() as u64 - 1;
    let _ = write!(
        out,
        "<h2>Data <span class=\"sub\" id=\"range\">{}</span></h2>{extra_head}\
         <div class=\"pager\" id=\"pager\" hidden>\
         <button id=\"pg-start\">Start</button>\
         <input id=\"pg-seek\" type=\"range\" min=\"0\" max=\"1000\" value=\"0\" title=\"Jump to a position in the file\">\
         <button id=\"pg-end\">End</button><span class=\"pg-pos\" id=\"pg-pos\"></span></div>",
        if rows.is_empty() {
            "no rows".to_string()
        } else if total.1 && rows.len() as u64 == total.0 {
            format!("all {} rows", num(total.0))
        } else {
            format!(
                "rows {}–{} of {}{}",
                num(first_row),
                num(last),
                if total.1 { "" } else { "≈ " },
                num(total.0)
            )
        }
    );
    out.push_str("<div class=\"scroll\" id=\"grid\"><table class=\"data\"><thead id=\"head\"><tr><th class=\"rownum\">#</th>");
    for (i, c) in columns.iter().enumerate() {
        let _ = write!(
            out,
            "<th><div class=\"cname\">{}</div><div class=\"ctype\">{}</div></th>",
            esc(c),
            esc(types.get(i).map(String::as_str).unwrap_or(""))
        );
    }
    out.push_str("</tr></thead><tbody id=\"rows\">");
    for (i, row) in rows.iter().enumerate() {
        let _ = write!(
            out,
            "<tr><td class=\"rownum\">{}</td>",
            first_row + i as u64
        );
        for c in 0..columns.len() {
            let numeric = types.get(c).is_some_and(|t| is_numeric(t));
            match row.get(c) {
                Some(Some(v)) => {
                    let (shown, cut) = crate::truncate(v, 200);
                    let cls = if numeric { " class=\"num\"" } else { "" };
                    if cut {
                        let _ = write!(
                            out,
                            "<td{cls} title=\"{}\">{}…</td>",
                            esc(crate::truncate(v, 2000).0),
                            esc(shown)
                        );
                    } else {
                        let _ = write!(out, "<td{cls}>{}</td>", esc(shown));
                    }
                }
                Some(None) => out.push_str("<td class=\"null\">null</td>"),
                None => out.push_str("<td></td>"),
            }
        }
        out.push_str("</tr>");
    }
    out.push_str("</tbody></table></div>");
    if rows.is_empty() {
        out.push_str("<div class=\"empty\">No rows.</div>");
    }
}

pub(crate) fn push_config(out: &mut String, cfg: &Value) {
    let _ = write!(
        out,
        "<script id=\"fp-rows\" type=\"application/json\">{}</script><script>{PAGER_JS}</script>",
        cfg.to_string().replace("</", "<\\/")
    );
}

/// Paging for the table: asks the extension (message handler `rows`) for
/// more rows. Without the handler (a plain browser) the first page is all.
const PAGER_JS: &str = r#"
(function(){
  var h=window.webkit&&webkit.messageHandlers&&webkit.messageHandlers.rows;
  var el=document.getElementById('fp-rows'); if(!h||!el) return;
  var cfg=JSON.parse(el.textContent);
  function $(id){return document.getElementById(id)}
  var body=$('rows'), grid=$('grid'), range=$('range'), pager=$('pager'), seek=$('pg-seek');
  var st={next:cfg.next,eof:cfg.eof,first:1,count:cfg.shown,exact:true,busy:false};
  function fmt(n){return n.toLocaleString('en-US')}
  function label(){
    if(!st.count){range.textContent='no rows';return}
    var a=st.first,b=st.first+st.count-1,t=cfg.total;
    range.textContent='rows '+(st.exact?'':'≈ ')+fmt(a)+'–'+fmt(b)+' of '+(cfg.exact_total?'':'≈ ')+fmt(t);
    var frac = cfg.kind==='sqlite' ? (a-1)/Math.max(1,t) : (st.lastStart||0)/Math.max(1,cfg.size);
    seek.value=Math.round(1000*Math.min(1,frac));
  }
  function add(rows){
    var f=document.createDocumentFragment();
    rows.forEach(function(r,i){
      var tr=document.createElement('tr'), n=document.createElement('td');
      n.className='rownum'; n.textContent=(st.exact?'':'≈')+fmt(st.first+st.count+i); tr.appendChild(n);
      for(var c=0;c<cfg.columns.length;c++){
        var td=document.createElement('td'), v=r[c];
        if(v===null){td.className='null';td.textContent='null'}
        else if(v!==undefined){
          if(cfg.nums[c]) td.className='num';
          if(v.length>200){td.textContent=v.slice(0,200)+'…';td.title=v.slice(0,2000)} else td.textContent=v;
        }
        tr.appendChild(td);
      }
      f.appendChild(tr);
    });
    body.appendChild(f); st.count+=rows.length;
  }
  function ask(o){
    o.kind=cfg.kind; o.columns=cfg.columns; o.avg=cfg.avg; o.header_end=cfg.header_end; if(o.table===undefined) o.table=cfg.table; o.total=cfg.total;
    st.busy=true;
    return h.postMessage(JSON.stringify(o)).then(function(s){st.busy=false;var c=JSON.parse(s);if(c.error)throw c.error;return c})
      .catch(function(e){st.busy=false;range.textContent='Error: '+e;throw e});
  }
  function replace(c){
    body.textContent=''; st.count=0; st.first=c.first_row; st.exact=c.exact; st.lastStart=c.start;
    add(c.rows); st.next=c.next; st.eof=c.eof; grid.scrollTop=0; label();
  }
  function jump(op,offset){ if(st.busy) return; ask({op:op,offset:offset}).then(replace) }
  pager.hidden = cfg.eof && cfg.kind!=='sqlite' ? true : false;
  if(cfg.kind==='sqlite' && cfg.exact_total && cfg.total<=cfg.shown) pager.hidden=true;
  $('pg-start').onclick=function(){jump('seek',0)};
  $('pg-end').onclick=function(){jump('end',0)};
  seek.onchange=function(){
    var frac=seek.value/1000;
    jump('seek', cfg.kind==='sqlite' ? Math.floor(cfg.total*frac) : Math.floor(cfg.size*frac));
  };
  grid.addEventListener('scroll',function(){
    if(st.busy||st.eof) return;
    if(grid.scrollTop+grid.clientHeight < grid.scrollHeight-400) return;
    ask({op:'next',offset:st.next}).then(function(c){ st.next=c.next; st.eof=c.eof; add(c.rows); label() });
  });
  window.fpRowsReset=function(newCfg,c){
    cfg=newCfg; replace(c);
    pager.hidden = cfg.exact_total && cfg.total<=c.rows.length;
  };
  window.fpRowsAsk=ask;
})();
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp(name: &str, data: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rows_view_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::File::create(&p).unwrap().write_all(data).unwrap();
        p
    }

    fn big_tsv(rows: usize) -> Vec<u8> {
        let mut s = String::from("id\tname\tscore\n");
        for i in 0..rows {
            let _ = writeln!(s, "{i}\tname_{i}\t{}.5", i % 100);
        }
        s.into_bytes()
    }

    #[test]
    fn tsv_first_page_and_paging() {
        let p = tmp("a.tsv", &big_tsv(10_000));
        let html = render(&p, Source::Tsv);
        assert!(html.contains("<div class=\"cname\">name</div>"));
        assert!(html.contains("<div class=\"ctype\">int</div>"));
        assert!(html.contains(">name_499<"));
        assert!(!html.contains(">name_500<"));
        assert!(
            html.contains("rows 1–500 of ≈ "),
            "{}",
            &html[html.find("id=\"range\"").unwrap()..][..80]
        );

        // Next page continues exactly where the first ended.
        let cfg_next = {
            let i = html.find("\"next\":").unwrap() + 7;
            html[i..]
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .unwrap()
                .parse::<u64>()
                .unwrap()
        };
        let r: Value = serde_json::from_str(&rows_request(
            &p,
            &format!(
                r#"{{"kind":"tsv","op":"next","offset":{cfg_next},"header_end":14,"avg":20}}"#
            ),
        ))
        .unwrap();
        assert_eq!(r["rows"][0][0], "500");
        assert_eq!(r["rows"].as_array().unwrap().len(), 500);

        // Jump to the middle: rows start on a line boundary, row number estimated.
        let size = std::fs::metadata(&p).unwrap().len();
        let r: Value = serde_json::from_str(&rows_request(
            &p,
            &format!(
                r#"{{"kind":"tsv","op":"seek","offset":{},"header_end":14,"avg":20}}"#,
                size / 2
            ),
        ))
        .unwrap();
        let id: u64 = r["rows"][0][0].as_str().unwrap().parse().unwrap();
        assert!(r["rows"][0][1].as_str().unwrap() == format!("name_{id}"));
        assert!((4_000..6_000).contains(&id));
        assert_eq!(r["exact"], false);

        // End: the last rows.
        let r: Value = serde_json::from_str(&rows_request(
            &p,
            r#"{"kind":"tsv","op":"end","header_end":14,"avg":20}"#,
        ))
        .unwrap();
        let rows = r["rows"].as_array().unwrap();
        assert_eq!(rows.last().unwrap()[0], "9999");
        assert_eq!(rows.len(), 500);
        assert_eq!(r["eof"], true);

        // Start again.
        let r: Value = serde_json::from_str(&rows_request(
            &p,
            r#"{"kind":"tsv","op":"seek","offset":0,"header_end":14,"avg":20}"#,
        ))
        .unwrap();
        assert_eq!(r["rows"][0][0], "0");
        assert_eq!(r["first_row"], 1);
    }

    #[test]
    fn jsonl_columns_and_paging() {
        let mut s = String::new();
        for i in 0..2000 {
            if i == 1500 {
                s.push_str("{\"id\": 1500, \"late\": true}\n");
            } else if i == 1600 {
                s.push_str("not json\n");
            } else {
                let _ = writeln!(
                    s,
                    "{{\"id\": {i}, \"text\": \"t{i}\", \"tags\": [1, 2], \"n\": null}}"
                );
            }
        }
        let p = tmp("a.jsonl", s.as_bytes());
        let html = render(&p, Source::Jsonl);
        for c in ["id", "text", "tags", "n", "…"] {
            assert!(
                html.contains(&format!("<div class=\"cname\">{c}</div>")),
                "{c}"
            );
        }
        assert!(html.contains(">[1,2]<"));
        assert!(html.contains("class=\"null\""));
        let cols = r#"["id","text","tags","n","…"]"#;
        let r: Value = serde_json::from_str(&rows_request(
            &p,
            &format!(
                r#"{{"kind":"jsonl","op":"seek","offset":{},"columns":{cols},"avg":50}}"#,
                s.find("{\"id\": 1499").unwrap()
            ),
        ))
        .unwrap();
        // Seeking lands on the next line start.
        assert_eq!(r["rows"][0][0], "1500");
        assert_eq!(r["rows"][0][4], "{\"late\":true}");
        let bad = r["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row[4].as_str().is_some_and(|v| v.contains("invalid JSON")))
            .is_some();
        assert!(bad);
    }

    #[test]
    fn small_and_odd_files() {
        let p = tmp("e.tsv", b"");
        render(&p, Source::Tsv);
        let p = tmp("h.tsv", b"a\tb\n");
        assert!(render(&p, Source::Tsv).contains("No rows."));
        let p = tmp("q.tsv", b"a\tb\n\"unclosed\t2\n3\t4\n");
        let h = render(&p, Source::Tsv);
        assert!(
            h.contains(">3<"),
            "a stray quote in TSV must not swallow rows"
        );
        let p = tmp("c.csv", b"a,b\n\"x, y\",2\n\"multi\nline\",3\n");
        let h = render(&p, Source::Csv);
        assert!(h.contains(">x, y<"));
        let p = tmp("ragged.tsv", b"a\n1\t2\t3\n");
        assert!(render(&p, Source::Tsv).contains("column 3"));
    }
}

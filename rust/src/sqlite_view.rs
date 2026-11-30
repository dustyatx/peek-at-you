//! SQLite databases: tables and views with row counts, the rows of a table
//! in the same table view as Parquet (with paging and a table picker), and
//! the schema with syntax-highlighted SQL.
//!
//! The file is opened read-only and immutable, so nothing is ever written
//! next to it (no journal, WAL or lock files) and a database another app has
//! open is never blocked.

use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

use crate::rows_view::{CHUNK_ROWS, Cell, is_numeric, push_config, stat, table_section};
use crate::{bytes, esc, num, page};

/// Time allowed for counting rows, for all tables together.
const COUNT_BUDGET: Duration = Duration::from_millis(800);
/// Tables listed, at most.
const MAX_TABLES: usize = 500;

pub fn is_sqlite(path: &Path) -> bool {
    let mut head = [0u8; 16];
    std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head))
        .is_ok()
        && &head == b"SQLite format 3\0"
}

fn open(path: &Path) -> rusqlite::Result<Connection> {
    // `immutable=1`: read without locks or journals (the sandbox can't create them anyway).
    let mut uri = String::from("file:");
    for &b in path.to_string_lossy().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/._-~".contains(&b) {
            uri.push(b as char);
        } else {
            let _ = write!(uri, "%{b:02X}");
        }
    }
    Connection::open_with_flags(
        format!("{uri}?mode=ro&immutable=1"),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

struct Object {
    name: String,
    kind: String,
    sql: String,
}

fn objects(db: &Connection) -> rusqlite::Result<Vec<Object>> {
    let mut stmt = db.prepare(
        "SELECT name, type, coalesce(sql, '') FROM sqlite_schema \
         WHERE type IN ('table','view','index','trigger') AND name NOT LIKE 'sqlite_%' \
         ORDER BY CASE type WHEN 'table' THEN 0 WHEN 'view' THEN 1 WHEN 'index' THEN 2 ELSE 3 END, name",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Object {
            name: r.get(0)?,
            kind: r.get(1)?,
            sql: r.get(2)?,
        })
    })?;
    Ok(rows.filter_map(Result::ok).take(MAX_TABLES * 4).collect())
}

fn quote_ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// Row count, or `None` when counting takes longer than the time left.
fn count(db: &mut Connection, table: &str, deadline: Instant) -> Option<u64> {
    if Instant::now() >= deadline {
        return None;
    }
    let _ = db.progress_handler(10_000, Some(move || Instant::now() >= deadline));
    let n = db
        .query_row(
            &format!("SELECT count(*) FROM {}", quote_ident(table)),
            [],
            |r| r.get::<_, i64>(0),
        )
        .ok()
        .map(|n| n.max(0) as u64);
    let _ = db.progress_handler(0, None::<fn() -> bool>);
    n
}

struct Page {
    columns: Vec<String>,
    types: Vec<String>,
    rows: Vec<Vec<Cell>>,
}

fn read_page(db: &Connection, table: &str, offset: u64) -> rusqlite::Result<Page> {
    let mut stmt = db.prepare(&format!(
        "SELECT * FROM {} LIMIT {CHUNK_ROWS} OFFSET {offset}",
        quote_ident(table)
    ))?;
    let columns: Vec<String> = stmt.column_names().map(|s| s.to_string()).collect();
    let types: Vec<String> = stmt
        .columns()
        .map(|c| c.decl_type().unwrap_or("").to_string())
        .collect();
    let n = columns.len();
    let mut rows = Vec::new();
    let mut q = stmt.query([])?;
    while let Some(r) = q.next()? {
        let mut row = Vec::with_capacity(n);
        for i in 0..n {
            row.push(match r.get_ref(i)? {
                ValueRef::Null => None,
                ValueRef::Integer(v) => Some(v.to_string()),
                ValueRef::Real(v) => Some(v.to_string()),
                ValueRef::Text(t) => Some(cell(&String::from_utf8_lossy(t))),
                ValueRef::Blob(b) => Some(format!("<blob, {}>", bytes(b.len() as u64))),
            });
        }
        rows.push(row);
    }
    Ok(Page {
        columns,
        types,
        rows,
    })
}

fn cell(s: &str) -> String {
    match s.char_indices().nth(4_000) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

pub fn render(path: &Path) -> String {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let fail = |msg: String| {
        page(
            &file_name,
            &format!("<div class=\"error\">{}</div>", esc(&msg)),
        )
    };
    if !is_sqlite(path) {
        return fail("This .db file is not a SQLite database.".into());
    }
    let mut db = match open(path) {
        Ok(db) => db,
        Err(e) => return fail(format!("Cannot open database: {e}")),
    };
    let objs = match objects(&db) {
        Ok(o) => o,
        Err(e) => return fail(format!("Cannot read the schema: {e}")),
    };
    let deadline = Instant::now() + COUNT_BUDGET;
    let tables: Vec<(&Object, Option<u64>)> = objs
        .iter()
        .filter(|o| o.kind == "table" || o.kind == "view")
        .take(MAX_TABLES)
        .map(|o| (o, count(&mut db, &o.name, deadline)))
        .collect();
    let page_size: i64 = db
        .query_row("PRAGMA page_size", [], |r| r.get(0))
        .unwrap_or(0);
    let version = rusqlite::version();

    let mut body = String::from("<div class=\"stats\">");
    stat(&mut body, "Format", "SQLite 3");
    stat(&mut body, "File size", &bytes(size));
    stat(
        &mut body,
        "Tables",
        &num(tables.iter().filter(|t| t.0.kind == "table").count() as u64),
    );
    stat(
        &mut body,
        "Views",
        &num(tables.iter().filter(|t| t.0.kind == "view").count() as u64),
    );
    stat(
        &mut body,
        "Indexes",
        &num(objs.iter().filter(|o| o.kind == "index").count() as u64),
    );
    stat(&mut body, "Page size", &bytes(page_size.max(0) as u64));
    body.push_str("</div>");

    // Table list with counts.
    if !tables.is_empty() {
        body.push_str("<h2>Tables</h2><div class=\"scroll\"><table class=\"schema\"><thead><tr><th>Name</th><th>Type</th><th class=\"num\">Rows</th><th>Columns</th></tr></thead><tbody>");
        for (o, n) in &tables {
            let cols: Vec<String> = db
                .prepare(&format!("SELECT * FROM {} LIMIT 0", quote_ident(&o.name)))
                .map(|s| s.column_names().map(|c| c.to_string()).collect())
                .unwrap_or_default();
            let _ = write!(
                body,
                "<tr><td class=\"mono\">{}</td><td>{}</td><td class=\"num\">{}</td><td class=\"wrap\">{}</td></tr>",
                esc(&o.name),
                esc(&o.kind),
                n.map(num).unwrap_or_else(|| "…".into()),
                esc(&cols.join(", "))
            );
        }
        body.push_str("</tbody></table></div>");
    }

    // Rows of the first table, with a picker for the others.
    let mut cfg = Value::Null;
    if let Some((first, n)) = tables.first() {
        let mut picker = String::from("<div class=\"pager\"><label>Table <select id=\"pg-table\">");
        for (o, _) in &tables {
            let _ = write!(picker, "<option value=\"{0}\">{0}</option>", esc(&o.name));
        }
        picker.push_str("</select></label></div>");
        match read_page(&db, &first.name, 0) {
            Ok(p) => {
                let total = match n {
                    Some(n) => (*n, true),
                    None => (p.rows.len() as u64, p.rows.len() < CHUNK_ROWS),
                };
                table_section(&mut body, &p.columns, &p.types, &p.rows, 1, total, &picker);
                cfg = config(&first.name, &p, total);
            }
            Err(e) => {
                let _ = write!(
                    body,
                    "<h2>Data</h2>{picker}<div class=\"error\">{}</div>",
                    esc(&e.to_string())
                );
            }
        }
    } else {
        body.push_str("<div class=\"empty\">This database has no tables.</div>");
    }

    // Schema, highlighted with the shared theme.
    if !objs.is_empty() {
        let sql: String = objs
            .iter()
            .filter(|o| !o.sql.is_empty())
            .map(|o| format!("{};\n", o.sql.trim()))
            .collect::<Vec<_>>()
            .join("\n");
        let code = match crate::code_view::syntax_for_token("sql") {
            Some(s) => {
                crate::code_view::highlight(&sql, s, Instant::now() + Duration::from_millis(500)).0
            }
            None => esc(&sql),
        };
        let _ = write!(
            body,
            "<details><summary><h2>Schema <span class=\"sub\">{} objects · SQLite {}</span></h2></summary><pre class=\"text hl\">{code}</pre></details>",
            num(objs.len() as u64),
            esc(version)
        );
    }
    if !cfg.is_null() {
        push_config(&mut body, &cfg);
        body.push_str(TABLE_PICKER_JS);
    }
    page(&file_name, &body)
}

fn config(table: &str, p: &Page, total: (u64, bool)) -> Value {
    json!({
        "kind": "sqlite",
        "table": table,
        "size": total.0,
        "header_end": 0,
        "next": p.rows.len(),
        "eof": total.1 && p.rows.len() as u64 >= total.0,
        "avg": 1,
        "columns": p.columns,
        "types": p.types,
        "nums": p.types.iter().map(|t| is_numeric(&t.to_ascii_uppercase())).collect::<Vec<_>>(),
        "total": total.0,
        "exact_total": total.1,
        "shown": p.rows.len(),
    })
}

/// Paging requests for SQLite (`offset` counts rows). `op: "table"` switches
/// tables and also returns the new columns.
pub fn rows_request(path: &Path, req: &Value) -> String {
    let run = || -> Result<Value, String> {
        let mut db = open(path).map_err(|e| e.to_string())?;
        let table = req["table"].as_str().unwrap_or("");
        // Only names that exist in the schema are queried.
        let known = objects(&db)
            .map_err(|e| e.to_string())?
            .into_iter()
            .any(|o| (o.kind == "table" || o.kind == "view") && o.name == table);
        if !known {
            return Err("unknown table".into());
        }
        let op = req["op"].as_str().unwrap_or("next");
        let total = if op == "table" || op == "end" {
            count(&mut db, table, Instant::now() + COUNT_BUDGET)
        } else {
            req["total"].as_u64()
        };
        let offset = match op {
            "end" => total.unwrap_or(0).saturating_sub(CHUNK_ROWS as u64),
            "table" => 0,
            _ => req["offset"].as_u64().unwrap_or(0),
        };
        let p = read_page(&db, table, offset).map_err(|e| e.to_string())?;
        let shown = p.rows.len() as u64;
        let mut out = json!({
            "rows": p.rows,
            "start": offset,
            "next": offset + shown,
            "eof": (shown as usize) < CHUNK_ROWS,
            "first_row": offset + 1,
            "exact": true,
        });
        if op == "table" {
            let t = match total {
                Some(n) => (n, true),
                None => (shown, (shown as usize) < CHUNK_ROWS),
            };
            out["config"] = config(table, &p, t);
        }
        Ok(out)
    };
    match run() {
        Ok(v) => v.to_string(),
        Err(e) => json!({ "error": e }).to_string(),
    }
}

/// Switching tables: fetch the table's first page and rebuild the header.
const TABLE_PICKER_JS: &str = r#"<script>
(function(){
  var sel=document.getElementById('pg-table'); if(!sel||!window.fpRowsAsk) return;
  sel.onchange=function(){
    var cfg=JSON.parse(document.getElementById('fp-rows').textContent);
    cfg.table=sel.value;
    window.fpRowsAsk({op:'table',table:sel.value}).then(function(c){
      var n=c.config, head=document.getElementById('head'), tr=document.createElement('tr');
      var th=document.createElement('th'); th.className='rownum'; th.textContent='#'; tr.appendChild(th);
      n.columns.forEach(function(name,i){
        var h=document.createElement('th'), a=document.createElement('div'), b=document.createElement('div');
        a.className='cname'; a.textContent=name; b.className='ctype'; b.textContent=n.types[i]||'';
        h.appendChild(a); h.appendChild(b); tr.appendChild(h);
      });
      head.textContent=''; head.appendChild(tr);
      window.fpRowsReset(n,c);
    });
  };
})();
</script>"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_and_pages() {
        let dir = std::env::temp_dir().join(format!("sqlite_view_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t q#1.sqlite");
        let _ = std::fs::remove_file(&p);
        {
            let db = Connection::open(&p).unwrap();
            db.execute_batch(
                "CREATE TABLE people(id INTEGER PRIMARY KEY, name TEXT, score REAL, pic BLOB);
                 CREATE TABLE \"odd \"\"name\"(x);
                 CREATE VIEW top AS SELECT * FROM people WHERE score > 5;
                 CREATE INDEX people_name ON people(name);",
            )
            .unwrap();
            let tx = db.unchecked_transaction().unwrap();
            for i in 0..1234 {
                tx.execute(
                    "INSERT INTO people(name, score, pic) VALUES (?1, ?2, x'0102')",
                    rusqlite::params![format!("p{i}"), (i % 10) as f64],
                )
                .unwrap();
            }
            tx.commit().unwrap();
        }
        let html = render(&p);
        assert!(html.contains(">1,234<"), "row count");
        assert!(html.contains("id, name, score, pic"));
        // Tables are listed by name; the first one's rows are shown.
        assert!(html.contains("<div class=\"cname\">x</div>"));
        assert!(html.contains("class=\"hl-keyword"), "schema highlighted");
        assert!(html.contains("odd &quot;name"));

        let r: Value = serde_json::from_str(&rows_request(
            &p,
            &json!({"kind":"sqlite","table":"people","op":"table"}),
        ))
        .unwrap();
        assert_eq!(r["rows"][0][1], "p0");
        assert_eq!(r["rows"][0][3], "<blob, 2 B>");
        assert_eq!(r["config"]["total"], 1234);

        let r: Value = serde_json::from_str(&rows_request(
            &p,
            &json!({"kind":"sqlite","table":"people","op":"next","offset":500,"total":1234}),
        ))
        .unwrap();
        assert_eq!(r["rows"][0][1], "p500");
        let r: Value = serde_json::from_str(&rows_request(
            &p,
            &json!({"kind":"sqlite","table":"people","op":"end"}),
        ))
        .unwrap();
        assert_eq!(r["rows"].as_array().unwrap().last().unwrap()[1], "p1233");
        assert_eq!(r["first_row"], 735);
        let r: Value = serde_json::from_str(&rows_request(
            &p,
            &json!({"kind":"sqlite","table":"odd \"name","op":"table"}),
        ))
        .unwrap();
        assert_eq!(r["config"]["columns"][0], "x");
        let r: Value = serde_json::from_str(&rows_request(
            &p,
            &json!({"kind":"sqlite","table":"people; DROP TABLE people","op":"table"}),
        ))
        .unwrap();
        assert_eq!(r["error"], "unknown table");
    }

    #[test]
    fn not_sqlite() {
        let dir = std::env::temp_dir().join(format!("sqlite_view_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("thumbs.db");
        std::fs::write(&p, b"not a database at all").unwrap();
        assert!(render(&p).contains("not a SQLite database"));
    }
}

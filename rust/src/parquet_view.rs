//! Parquet: footer metadata, schema and the first rows as a table.
//! Only the footer and the leading rows are read, so large files stay fast.

use std::fmt::Write as _;
use std::fs::File;
use std::path::Path;

use crate::{bytes, esc, num, page, truncate};

use arrow_array::RecordBatch;
use arrow_cast::display::{ArrayFormatter, FormatOptions};
use parquet::arrow::ProjectionMask;
use parquet::arrow::arrow_reader::{
    ArrowReaderOptions, ParquetRecordBatchReaderBuilder, RowSelection, RowSelector,
};
use parquet::file::metadata::{PageIndexPolicy, ParquetMetaData};

#[derive(Clone, Debug)]
pub struct Options {
    /// Maximum number of data rows to show.
    pub max_rows: usize,
    /// Maximum number of top-level columns to show in the data table.
    pub max_cols: usize,
    /// Cell text longer than this is truncated with an ellipsis.
    pub max_cell_chars: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_rows: 500,
            max_cols: 200,
            max_cell_chars: 200,
        }
    }
}

/// Render the preview page. Never fails: errors are shown inside the page.
pub fn render(path: &Path, opts: &Options) -> String {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let file_size = std::fs::metadata(path).map(|m| m.len()).ok();

    let mut body = String::new();
    match build_body(path, file_size, opts, &mut body) {
        Ok(()) => {}
        Err(e) => {
            let _ = write!(
                body,
                "<div class=\"error\"><b>Could not read this file as Parquet.</b><br>{}</div>",
                esc(&e)
            );
        }
    }
    page(&file_name, &body)
}

fn build_body(
    path: &Path,
    file_size: Option<u64>,
    opts: &Options,
    out: &mut String,
) -> Result<(), String> {
    let file = File::open(path).map_err(|e| format!("Cannot open file: {e}"))?;
    let builder = ParquetRecordBatchReaderBuilder::try_new_with_options(
        file,
        ArrowReaderOptions::new().with_offset_index_policy(PageIndexPolicy::Optional),
    )
    .map_err(|e| e.to_string())?;

    let meta = builder.metadata().clone();
    let total_rows = meta.file_metadata().num_rows().max(0) as u64;

    write_summary(&meta, file_size, out);

    // ---- Data ----
    let data = read_rows(builder, &meta, opts);
    match data {
        Ok((batches, shown_cols, total_cols)) => {
            let shown_rows: usize = batches.iter().map(|b| b.num_rows()).sum();
            let _ = write!(out, "<h2>Data <span class=\"sub\">");
            if (shown_rows as u64) < total_rows {
                let _ = write!(
                    out,
                    "first {} of {} rows",
                    num(shown_rows as u64),
                    num(total_rows)
                );
            } else {
                let _ = write!(out, "all {} rows", num(total_rows));
            }
            if shown_cols < total_cols {
                let _ = write!(out, " · first {shown_cols} of {total_cols} columns");
            }
            out.push_str("</span></h2>");
            write_data_table(&batches, opts, out);
        }
        Err(e) => {
            let _ = write!(
                out,
                "<h2>Data</h2><div class=\"error\">Could not decode rows: {}</div>",
                esc(&e)
            );
        }
    }

    write_schema(&meta, out);
    write_kv_metadata(&meta, out);
    Ok(())
}

type Rows = (Vec<RecordBatch>, usize, usize);

fn read_rows(
    builder: ParquetRecordBatchReaderBuilder<File>,
    meta: &ParquetMetaData,
    opts: &Options,
) -> Result<Rows, String> {
    let total_cols = builder.schema().fields().len();
    let shown_cols = total_cols.min(opts.max_cols);

    // Only touch the row groups needed to cover max_rows, and select exactly
    // the leading rows so the page index can skip the rest.
    let mut groups = Vec::new();
    let mut covered: usize = 0;
    for (i, rg) in meta.row_groups().iter().enumerate() {
        if covered >= opts.max_rows {
            break;
        }
        groups.push(i);
        covered += rg.num_rows().max(0) as usize;
    }
    let take = covered.min(opts.max_rows);
    let mut selectors = vec![RowSelector::select(take)];
    if covered > take {
        selectors.push(RowSelector::skip(covered - take));
    }

    let mut builder = builder
        .with_row_groups(groups)
        .with_row_selection(RowSelection::from(selectors))
        .with_batch_size(opts.max_rows.max(1))
        .with_limit(opts.max_rows);
    if shown_cols < total_cols {
        let mask = ProjectionMask::roots(builder.parquet_schema(), 0..shown_cols);
        builder = builder.with_projection(mask);
    }

    let reader = builder.build().map_err(|e| e.to_string())?;
    let mut batches = Vec::new();
    let mut n = 0;
    for batch in reader {
        let batch = batch.map_err(|e| e.to_string())?;
        n += batch.num_rows();
        batches.push(batch);
        if n >= opts.max_rows {
            break;
        }
    }
    Ok((batches, shown_cols, total_cols))
}

fn write_summary(meta: &ParquetMetaData, file_size: Option<u64>, out: &mut String) {
    let fm = meta.file_metadata();
    let leaf_cols = fm.schema_descr().num_columns();
    let top_cols = fm.schema_descr().root_schema().get_fields().len();

    let mut codecs: Vec<String> = Vec::new();
    let mut uncompressed: i64 = 0;
    for rg in meta.row_groups() {
        for c in rg.columns() {
            let name = format!("{:?}", c.compression());
            let name = name.split('(').next().unwrap_or(&name).to_string();
            if !codecs.contains(&name) {
                codecs.push(name);
            }
            uncompressed += c.uncompressed_size();
        }
    }

    out.push_str("<div class=\"stats\">");
    let mut stat = |label: &str, value: String| {
        let _ = write!(
            out,
            "<div class=\"stat\"><div class=\"label\">{}</div><div class=\"value\">{}</div></div>",
            esc(label),
            esc(&value)
        );
    };
    stat("Rows", num(fm.num_rows().max(0) as u64));
    if top_cols == leaf_cols {
        stat("Columns", num(top_cols as u64));
    } else {
        stat(
            "Columns",
            format!("{} ({} leaf)", num(top_cols as u64), num(leaf_cols as u64)),
        );
    }
    stat("Row groups", num(meta.num_row_groups() as u64));
    if let Some(sz) = file_size {
        stat("File size", bytes(sz));
    }
    if uncompressed > 0 {
        stat("Uncompressed", bytes(uncompressed as u64));
    }
    if !codecs.is_empty() {
        stat("Compression", codecs.join(", "));
    }
    stat("Format", format!("v{}", fm.version()));
    if let Some(cb) = fm.created_by() {
        stat("Created by", cb.to_string());
    }
    out.push_str("</div>");
}

fn write_data_table(batches: &[RecordBatch], opts: &Options, out: &mut String) {
    let Some(first) = batches.first() else {
        out.push_str("<div class=\"empty\">No rows.</div>");
        return;
    };
    let schema = first.schema();
    let fmt_opts = FormatOptions::default().with_display_error(true);

    out.push_str(
        "<div class=\"scroll\"><table class=\"data\"><thead><tr><th class=\"rownum\">#</th>",
    );
    for f in schema.fields() {
        let _ = write!(
            out,
            "<th><div class=\"cname\">{}</div><div class=\"ctype\">{}</div></th>",
            esc(f.name()),
            esc(&short_type(f.data_type()))
        );
    }
    out.push_str("</tr></thead><tbody>");

    let mut row_no: usize = 0;
    for batch in batches {
        let cols: Vec<_> = batch
            .columns()
            .iter()
            .map(|a| {
                let numeric = a.data_type().is_numeric();
                (
                    a,
                    ArrayFormatter::try_new(a.as_ref(), &fmt_opts).ok(),
                    numeric,
                )
            })
            .collect();
        for r in 0..batch.num_rows() {
            row_no += 1;
            let _ = write!(out, "<tr><td class=\"rownum\">{row_no}</td>");
            for (arr, fmt, numeric) in &cols {
                if arr.is_null(r) {
                    out.push_str("<td class=\"null\">null</td>");
                    continue;
                }
                let text = match fmt {
                    Some(f) => f.value(r).to_string(),
                    None => "?".to_string(),
                };
                let (shown, cut) = truncate(&text, opts.max_cell_chars);
                let cls = if *numeric { " class=\"num\"" } else { "" };
                if cut {
                    let _ = write!(
                        out,
                        "<td{cls} title=\"{}\">{}…</td>",
                        esc(truncate(&text, 2000).0),
                        esc(shown)
                    );
                } else {
                    let _ = write!(out, "<td{cls}>{}</td>", esc(shown));
                }
            }
            out.push_str("</tr>");
        }
    }
    out.push_str("</tbody></table></div>");
}

fn write_schema(meta: &ParquetMetaData, out: &mut String) {
    let descr = meta.file_metadata().schema_descr();
    let n = descr.num_columns();
    let mut comp = vec![0i64; n];
    let mut uncomp = vec![0i64; n];
    let mut nulls: Vec<Option<u64>> = vec![Some(0); n];
    let mut codec: Vec<String> = vec![String::new(); n];
    for rg in meta.row_groups() {
        for (i, c) in rg.columns().iter().enumerate().take(n) {
            comp[i] += c.compressed_size();
            uncomp[i] += c.uncompressed_size();
            nulls[i] = match (nulls[i], c.statistics().and_then(|s| s.null_count_opt())) {
                (Some(a), Some(b)) => Some(a + b),
                _ => None,
            };
            if codec[i].is_empty() {
                codec[i] = format!("{:?}", c.compression());
            }
        }
    }

    let _ = write!(
        out,
        "<details open><summary><h2>Schema <span class=\"sub\">{} leaf columns</span></h2></summary>",
        num(n as u64)
    );
    out.push_str(
        "<div class=\"scroll\"><table class=\"schema\"><thead><tr><th>Column</th><th>Physical</th>\
         <th>Logical</th><th>Rep.</th><th>Compression</th><th class=\"num\">Compressed</th>\
         <th class=\"num\">Uncompressed</th><th class=\"num\">Nulls</th></tr></thead><tbody>",
    );
    for (i, col) in descr.columns().iter().enumerate() {
        let logical = col
            .logical_type_ref()
            .map(|l| format!("{l:?}"))
            .unwrap_or_else(|| {
                let ct = format!("{:?}", col.converted_type());
                if ct == "NONE" { String::new() } else { ct }
            });
        let rep = format!("{:?}", col.self_type().get_basic_info().repetition());
        let _ = write!(
            out,
            "<tr><td class=\"mono\">{}</td><td>{:?}</td><td>{}</td><td>{}</td><td>{}</td>\
             <td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
            esc(&col.path().string()),
            col.physical_type(),
            esc(&logical),
            esc(&rep),
            esc(&codec[i]),
            bytes(comp[i].max(0) as u64),
            bytes(uncomp[i].max(0) as u64),
            nulls[i].map(num).unwrap_or_else(|| "–".into()),
        );
    }
    out.push_str("</tbody></table></div></details>");
}

fn write_kv_metadata(meta: &ParquetMetaData, out: &mut String) {
    let Some(kvs) = meta.file_metadata().key_value_metadata() else {
        return;
    };
    if kvs.is_empty() {
        return;
    }
    let _ = write!(
        out,
        "<details><summary><h2>Key/value metadata <span class=\"sub\">{} entries</span></h2></summary>\
         <div class=\"scroll\"><table class=\"schema\"><thead><tr><th>Key</th><th>Value</th></tr></thead><tbody>",
        kvs.len()
    );
    for kv in kvs {
        let v = kv.value.as_deref().unwrap_or("");
        let (shown, cut) = truncate(v, 1000);
        let _ = write!(
            out,
            "<tr><td class=\"mono\">{}</td><td class=\"mono wrap\">{}{}</td></tr>",
            esc(&kv.key),
            esc(shown),
            if cut { "…" } else { "" }
        );
    }
    out.push_str("</tbody></table></div></details>");
}

// ---------- helpers ----------

fn short_type(t: &arrow_schema::DataType) -> String {
    use arrow_schema::DataType::*;
    match t {
        List(f) | LargeList(f) | ListView(f) | LargeListView(f) => {
            format!("list<{}>", short_type(f.data_type()))
        }
        FixedSizeList(f, n) => format!("list<{}>[{n}]", short_type(f.data_type())),
        Struct(fs) => format!("struct<{}>", fs.len()),
        Map(_, _) => "map".into(),
        Dictionary(_, v) => format!("dict<{}>", short_type(v)),
        Timestamp(u, tz) => {
            let u = match u {
                arrow_schema::TimeUnit::Second => "s",
                arrow_schema::TimeUnit::Millisecond => "ms",
                arrow_schema::TimeUnit::Microsecond => "µs",
                arrow_schema::TimeUnit::Nanosecond => "ns",
            };
            match tz {
                Some(tz) => format!("timestamp[{u}, {tz}]"),
                None => format!("timestamp[{u}]"),
            }
        }
        other => other.to_string(),
    }
}

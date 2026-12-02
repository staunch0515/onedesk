//! Round 15 (X2, D239): an action's result given as a data file instead of inline content.
//!
//! The action returns `{ output: { type: "table", file, header?, columns? } }` or
//! `{ output: { type: "text", file } }`. `file` is a path relative to the plugin's own folder
//! (`plugin-data/<id>/`) or an absolute path the plugin may read (the same rules as a
//! `transfer` file end). The kernel reads the file itself: its content never passes through the
//! sandbox's memory.
//!
//! - Tables are CSV (RFC 4180, UTF-8, `,`, `"`-quoted, LF or CRLF). An unquoted empty field is
//!   `null`, a quoted empty field is `""` (so a program's NULL and empty text stay apart).
//!   `header` (default true): the first record names the columns. `columns`, if given, replaces
//!   the names and must have as many entries as the records have fields.
//! - The whole file is read once: every record counts toward `total`; at most `MAX_ROWS` rows
//!   and about 6 MB of cells are kept in the run (`truncated`). A table that was cut keeps a copy
//!   of the file in `<workspace>/run-files/` so that `run.export` writes all rows; the copy goes
//!   when the run is deleted.
//! - A file inside the plugin's own folder is handed over: the kernel removes it after reading.
//!   A file in a granted folder stays.
//! - Text: at most `MAX_TEXT_BYTES`, cut at a character boundary.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use onedesk_protocol::{OutputColumn, RunOutput, TextAppearance};
use serde_json::{Map, Value};

/// Cells kept in a run's table (serialized, roughly); the rest only counts toward `total`.
pub const MAX_CELL_BYTES: usize = 6 * 1024 * 1024;
pub const MAX_TEXT_BYTES: usize = 6 * 1024 * 1024;
/// The folder (in the workspace) of full results kept for export.
pub const RUN_FILES: &str = "run-files";

/// Review #10: a longer field is cut here (and the table marked `truncated`).
pub const MAX_FIELD_BYTES: usize = 1024 * 1024;
/// Review #10: a record's fields together; beyond it the rest of the record is dropped.
pub const MAX_RECORD_BYTES: usize = 4 * 1024 * 1024;
/// Review #11: a byte offset is kept for every this many records.
pub const INDEX_EVERY: u64 = 1000;

/// Reads CSV records one at a time.
pub struct CsvReader<R: Read> {
    r: BufReader<R>,
    done: bool,
    /// Byte offset of the next byte to read (in the whole file).
    pub pos: u64,
    /// Some field or record was longer than allowed and was cut.
    pub clipped: bool,
}

fn add(field: &mut Vec<u8>, rec_bytes: &mut usize, clipped: &mut bool, c: u8) {
    if field.len() >= MAX_FIELD_BYTES || *rec_bytes >= MAX_RECORD_BYTES {
        *clipped = true;
    } else {
        field.push(c);
        *rec_bytes += 1;
    }
}

impl<R: Read> CsvReader<R> {
    pub fn new(r: R) -> Self {
        Self::at(r, 0)
    }

    /// A reader of a stream already positioned at byte `pos` of the file.
    pub fn at(r: R, pos: u64) -> Self {
        CsvReader { r: BufReader::with_capacity(64 * 1024, r), done: false, pos, clipped: false }
    }

    fn byte(&mut self) -> std::io::Result<Option<u8>> {
        let buf = self.r.fill_buf()?;
        if buf.is_empty() {
            return Ok(None);
        }
        let b = buf[0];
        self.r.consume(1);
        self.pos += 1;
        Ok(Some(b))
    }

    fn peek(&mut self) -> std::io::Result<Option<u8>> {
        Ok(self.r.fill_buf()?.first().copied())
    }

    /// The next record (`None` at the end). A field is `None` when it was empty and unquoted.
    pub fn record(&mut self) -> std::io::Result<Option<Vec<Option<String>>>> {
        if self.done {
            return Ok(None);
        }
        // Review #10: a UTF-8 byte order mark at the start of the file is no data.
        if self.pos == 0 && self.r.fill_buf()?.starts_with(b"\xEF\xBB\xBF") {
            self.r.consume(3);
            self.pos = 3;
        }
        let mut rec: Vec<Option<String>> = Vec::new();
        let mut field: Vec<u8> = Vec::new();
        let (mut rec_bytes, mut clipped) = (0usize, false);
        let mut quoted = false;
        let mut any = false;
        let finish = |field: &mut Vec<u8>, quoted: bool| -> Option<String> {
            let f = std::mem::take(field);
            if f.is_empty() && !quoted {
                None
            } else {
                Some(String::from_utf8(f).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
            }
        };
        let result = loop {
            let Some(b) = self.byte()? else {
                self.done = true;
                if !any {
                    break None;
                }
                rec.push(finish(&mut field, quoted));
                break Some(rec);
            };
            any = true;
            match b {
                b'"' if field.is_empty() && !quoted => {
                    quoted = true;
                    // Inside quotes until the closing quote; `""` is one quote.
                    loop {
                        match self.byte()? {
                            None => break,
                            Some(b'"') => {
                                if self.peek()? == Some(b'"') {
                                    self.byte()?;
                                    add(&mut field, &mut rec_bytes, &mut clipped, b'"');
                                } else {
                                    break;
                                }
                            }
                            Some(c) => add(&mut field, &mut rec_bytes, &mut clipped, c),
                        }
                    }
                }
                b',' => {
                    rec.push(finish(&mut field, quoted));
                    quoted = false;
                }
                b'\r' if self.peek()? == Some(b'\n') => {}
                b'\n' => {
                    rec.push(finish(&mut field, quoted));
                    break Some(rec);
                }
                c => add(&mut field, &mut rec_bytes, &mut clipped, c),
            }
        };
        self.clipped |= clipped;
        Ok(result)
    }
}

fn bad(m: impl Into<String>) -> String {
    m.into()
}

fn numeric(v: &str) -> bool {
    !v.is_empty() && v.trim() == v && v.parse::<f64>().is_ok_and(f64::is_finite)
}

/// What reading a data file gave.
pub struct FromFile {
    pub output: RunOutput,
    /// The table was cut: keep the file for a full export.
    pub cut: bool,
    /// Review #11: byte offsets of records 0, 1000, 2000… (after the header), for `run.rows`.
    pub offsets: Vec<u64>,
}

/// Round 17 (X10): the `appearance` of an output from a file.
fn appearance_of(o: &Map<String, Value>) -> Result<Option<TextAppearance>, String> {
    match o.get("appearance") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|_| bad("appearance must be \"plain\" or \"terminal\"")),
    }
}

/// Reads an output data file. `o` is the plugin's output object (without `file`).
pub fn read(path: &Path, o: &Map<String, Value>) -> Result<FromFile, String> {
    let ty = o.get("type").and_then(Value::as_str).unwrap_or_default();
    for k in o.keys() {
        let ok = match ty {
            "table" => ["type", "header", "columns", "appearance", "toneColumn", "lineColumn"].contains(&k.as_str()),
            "text" => k == "type" || k == "appearance",
            _ => false,
        };
        if !ok {
            return Err(bad(format!("{ty:?} output from a file does not take {k:?}")));
        }
    }
    let f = std::fs::File::open(path).map_err(|e| bad(format!("data file: {e}")))?;
    match ty {
        "text" => {
            let mut buf = Vec::new();
            f.take(MAX_TEXT_BYTES as u64 + 4).read_to_end(&mut buf).map_err(|e| e.to_string())?;
            if buf.starts_with(b"\xEF\xBB\xBF") {
                buf.drain(..3);
            }
            let mut text = String::from_utf8_lossy(&buf).into_owned();
            if text.len() > MAX_TEXT_BYTES {
                let mut i = MAX_TEXT_BYTES;
                while !text.is_char_boundary(i) {
                    i -= 1;
                }
                text.truncate(i);
            }
            let appearance = appearance_of(o)?;
            Ok(FromFile { output: RunOutput::Text { text, line_tones: None, appearance, format: None }, cut: false, offsets: vec![] })
        }
        "table" => {
            let header = match o.get("header") {
                None => true,
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err(bad("header must be true or false")),
            };
            let given: Option<Vec<OutputColumn>> = match o.get("columns") {
                None => None,
                Some(v) => Some(serde_json::from_value(v.clone()).map_err(|e| format!("columns: {e}"))?),
            };
            let mut rd = CsvReader::new(f);
            let first = if header { rd.record().map_err(|e| e.to_string())? } else { None };
            let mut rows: Vec<Vec<Value>> = Vec::new();
            let (mut total, mut size, mut cut, mut width) = (0u64, 0usize, false, first.as_ref().map(Vec::len));
            if let Some(g) = &given {
                width = Some(g.len());
            }
            let mut offsets: Vec<u64> = Vec::new();
            loop {
                if total % INDEX_EVERY == 0 && offsets.len() as u64 == total / INDEX_EVERY {
                    offsets.push(rd.pos);
                }
                let Some(rec) = rd.record().map_err(|e| e.to_string())? else { break };
                // A blank line is no record (a one-column file's empty value is written `""`).
                if rec.len() == 1 && rec[0].is_none() {
                    continue;
                }
                let w = *width.get_or_insert(rec.len());
                if rec.len() != w {
                    return Err(bad(format!("record {} has {} fields, expected {w}", total + 1, rec.len())));
                }
                total += 1;
                if cut {
                    continue;
                }
                let cost: usize = rec.iter().map(|c| c.as_ref().map_or(4, |s| s.len() + 3)).sum::<usize>() + 2;
                if rows.len() >= crate::runs::MAX_ROWS || size + cost > MAX_CELL_BYTES {
                    cut = true;
                    continue;
                }
                size += cost;
                rows.push(rec.into_iter().map(|c| c.map_or(Value::Null, Value::String)).collect());
            }
            let width = width.unwrap_or(0);
            let columns = match (given, first) {
                (Some(g), Some(f)) if f.len() != g.len() => {
                    return Err(bad(format!("{} columns given, the header has {}", g.len(), f.len())));
                }
                (Some(g), _) => g,
                (None, first) => (0..width)
                    .map(|i| {
                        let label = first.as_ref().and_then(|f| f[i].clone()).unwrap_or_else(|| (i + 1).to_string());
                        let all_numbers = !rows.is_empty()
                            && rows.iter().all(|r| match &r[i] {
                                Value::String(s) => numeric(s),
                                _ => true,
                            })
                            && rows.iter().any(|r| !r[i].is_null());
                        OutputColumn { key: format!("c{i}"), label, numeric: all_numbers.then_some(true) }
                    })
                    .collect(),
            };
            // Review #10: a field or record that was too long makes the table `truncated` (and
            // the file is kept, though the kept copy reads the same way).
            let truncated = cut || rd.clipped;
            let text_key = |k: &str| -> Result<Option<String>, String> {
                match o.get(k) {
                    None | Some(Value::Null) => Ok(None),
                    Some(Value::String(s)) => Ok(Some(s.clone())),
                    Some(_) => Err(bad(format!("{k} must be a column key"))),
                }
            };
            for k in ["toneColumn", "lineColumn"] {
                if let Some(c) = text_key(k)?.filter(|c| !columns.iter().any(|x| x.key == *c)) {
                    return Err(bad(format!("{k} {c:?} is not a column")));
                }
            }
            let output = RunOutput::Table {
                columns,
                rows,
                total,
                truncated,
                paged: Some(true),
                appearance: appearance_of(o)?,
                tone_column: text_key("toneColumn")?,
                line_column: text_key("lineColumn")?,
            };
            Ok(FromFile { output, cut, offsets })
        }
        other => Err(bad(format!("output type {other:?} cannot come from a file"))),
    }
}

/// Where a run's kept full result is (`<id>.csv`, `<id>.h.csv` when its first record is a header).
pub fn kept(ws: &Path, run: &str) -> Option<(PathBuf, bool)> {
    let dir = ws.join(RUN_FILES);
    [(format!("{run}.h.csv"), true), (format!("{run}.csv"), false)]
        .into_iter()
        .map(|(n, h)| (dir.join(n), h))
        .find(|(p, _)| p.is_file())
}

/// Review #11: the record offsets of a kept file (`<id>.idx`), if written.
pub fn kept_index(ws: &Path, run: &str) -> Option<Vec<u64>> {
    let text = std::fs::read_to_string(ws.join(RUN_FILES).join(format!("{run}.idx"))).ok()?;
    serde_json::from_str(&text).ok()
}

/// Removes all retained result files for a run after its database row has been deleted.
pub fn remove_kept(ws: &Path, run: &str) {
    let dir = ws.join(RUN_FILES);
    for name in [format!("{run}.csv"), format!("{run}.h.csv"), format!("{run}.idx"), format!("{run}.file")] {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

pub fn keep(ws: &Path, run: &str, from: &Path, header: bool, take: bool, offsets: &[u64]) -> std::io::Result<()> {
    let dir = ws.join(RUN_FILES);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(format!("{run}.idx")), serde_json::to_vec(offsets).unwrap_or_default())?;
    let to = dir.join(if header { format!("{run}.h.csv") } else { format!("{run}.csv") });
    if take && std::fs::rename(from, &to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, &to).map(|_| ())
}

// ---- D567: a file output (`RunOutput::File`) ----

/// Largest file output kept beside a run. A table's data file is kept whole for export; a file is the same, with a
/// ceiling so that one action cannot fill the disk (jabiz's own exports stop at 100 000 rows).
pub const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;
/// Largest “not kept” file held in the worker's memory, and how many are held (the oldest goes first).
pub const MAX_HELD_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub const HELD_FILES: usize = 5;
/// Longest file name.
pub const MAX_FILE_NAME: usize = 200;

/// The media types a file output may have, with how the kernel recognizes the content and the name endings that go
/// with it. The type the plugin names must be here and match the content: the shell (and a browser on the web
/// version) is handed only these.
pub const FILE_TYPES: &[(&str, Sniff, &[&str])] = &[
    ("text/csv", Sniff::Text, &[".csv"]),
    ("text/plain", Sniff::Text, &[".txt", ".log"]),
    ("application/json", Sniff::Text, &[".json"]),
    ("application/pdf", Sniff::Magic(b"%PDF-"), &[".pdf"]),
    ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", Sniff::Magic(b"PK\x03\x04"), &[".xlsx"]),
    ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", Sniff::Magic(b"PK\x03\x04"), &[".docx"]),
    ("application/zip", Sniff::Magic(b"PK\x03\x04"), &[".zip"]),
    ("image/png", Sniff::Magic(b"\x89PNG\r\n\x1a\n"), &[".png"]),
    ("image/jpeg", Sniff::Magic(b"\xff\xd8\xff"), &[".jpg", ".jpeg"]),
];

#[derive(Debug, Clone, Copy)]
pub enum Sniff {
    /// UTF-8 without NUL (the first 8 KB; a character cut at the end is fine).
    Text,
    /// Starts with these bytes.
    Magic(&'static [u8]),
}

/// A plain file name: no folders, no control characters, not hidden, at most `MAX_FILE_NAME` characters.
pub fn file_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_FILE_NAME
        && !name.starts_with('.')
        && !name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
}

/// Checks a file output: its name, its declared media type against `FILE_TYPES`, its ending and its first bytes.
pub fn check_file(name: &str, media: &str, head: &[u8]) -> Result<(), String> {
    if !file_name_ok(name) {
        return Err(format!("file name {name:?} is not a plain file name"));
    }
    let Some((_, sniff, ends)) = FILE_TYPES.iter().find(|(t, _, _)| *t == media) else {
        return Err(format!("media type {media:?} is not allowed"));
    };
    let lower = name.to_lowercase();
    if !ends.iter().any(|e| lower.ends_with(e)) {
        return Err(format!("{name:?} does not end like a {media} file"));
    }
    let ok = match sniff {
        Sniff::Magic(m) => head.starts_with(m),
        Sniff::Text => {
            !head.contains(&0)
                && match std::str::from_utf8(head) {
                    Ok(_) => true,
                    Err(e) => e.error_len().is_none() && head.len() - e.valid_up_to() < 4,
                }
        }
    };
    if ok {
        Ok(())
    } else {
        Err(format!("the content of {name:?} is not {media}"))
    }
}

/// Where a run's kept file output is (`<id>.file`).
pub fn kept_file(ws: &Path, run: &str) -> Option<PathBuf> {
    Some(ws.join(RUN_FILES).join(format!("{run}.file"))).filter(|p| p.is_file())
}

/// Keeps a file output beside its run (moved when the plugin hands it over, copied otherwise).
pub fn keep_file(ws: &Path, run: &str, from: &Path, take: bool) -> std::io::Result<()> {
    let dir = ws.join(RUN_FILES);
    std::fs::create_dir_all(&dir)?;
    let to = dir.join(format!("{run}.file"));
    if take && std::fs::rename(from, &to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, &to).map(|_| ())
}

/// Removes kept files whose run is gone.
pub fn sweep(ws: &Path, exists: impl Fn(&str) -> bool) {
    let Ok(rd) = std::fs::read_dir(ws.join(RUN_FILES)) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let id = name.split('.').next().unwrap_or_default();
        if !exists(id) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn recs(s: &str) -> Vec<Vec<Option<String>>> {
        let mut r = CsvReader::new(s.as_bytes());
        let mut out = vec![];
        while let Some(x) = r.record().unwrap() {
            out.push(x);
        }
        out
    }

    fn o(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn csv_quotes_line_breaks_and_null_versus_empty() {
        let s = "a,b,c\r\n1,\"x,\"\"y\"\"\nz\",\n,\"\",3\n";
        let r = recs(s);
        assert_eq!(r.len(), 3);
        assert_eq!(r[1], vec![Some("1".into()), Some("x,\"y\"\nz".into()), None]);
        assert_eq!(r[2], vec![None, Some(String::new()), Some("3".into())]);
        // No final line break.
        assert_eq!(recs("a,b"), vec![vec![Some("a".into()), Some("b".into())]]);
        assert!(recs("").is_empty());
    }

    #[test]
    fn a_bom_is_skipped_and_long_fields_and_records_are_cut() {
        assert_eq!(recs("\u{feff}a,b\n1,2\n")[0], vec![Some("a".into()), Some("b".into())]);
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("r.csv");
        let long = "x".repeat(MAX_FIELD_BYTES + 10);
        std::fs::write(&p, format!("a,b\n{long},1\n2,3\n")).unwrap();
        let r = read(&p, &o(json!({ "type": "table" }))).unwrap();
        let RunOutput::Table { rows, total, truncated, .. } = r.output else { panic!() };
        assert_eq!((total, truncated), (2, true));
        assert_eq!(rows[0][0].as_str().unwrap().len(), MAX_FIELD_BYTES);
        assert_eq!(rows[1], vec![json!("2"), json!("3")]);
        // A record over 4 MB keeps its first 4 MB of fields (the rest of the record is dropped).
        let field = "y".repeat(MAX_FIELD_BYTES);
        let data = format!("{f},{f},{f},{f},{f}\nz\n", f = field).into_bytes();
        let mut rd = CsvReader::new(data.as_slice());
        let rec = rd.record().unwrap().unwrap();
        let kept: usize = rec.iter().map(|c| c.as_ref().map_or(0, String::len)).sum();
        assert!(kept <= MAX_RECORD_BYTES && rd.clipped);
        assert_eq!(rd.record().unwrap().unwrap(), vec![Some("z".to_string())]);
    }

    #[test]
    fn offsets_point_at_every_thousandth_record() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("r.csv");
        let mut s = String::from("n\n");
        for i in 0..2500 {
            s.push_str(&format!("{i}\n"));
        }
        std::fs::write(&p, &s).unwrap();
        let r = read(&p, &o(json!({ "type": "table" }))).unwrap();
        assert_eq!(r.offsets.len(), 3);
        for (k, off) in r.offsets.iter().enumerate() {
            let mut f = std::fs::File::open(&p).unwrap();
            std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(*off)).unwrap();
            let mut rd = CsvReader::at(f, *off);
            assert_eq!(rd.record().unwrap().unwrap(), vec![Some((k * 1000).to_string())]);
        }
    }

    #[test]
    fn a_table_file_is_read_counted_and_typed() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("r.csv");
        std::fs::write(&p, "id,name\n1,ann\n2,\n10,\"\"\n").unwrap();
        let r = read(&p, &o(json!({ "type": "table" }))).unwrap();
        let RunOutput::Table { columns, rows, total, truncated, .. } = r.output else { panic!() };
        assert_eq!(total, 3);
        assert!(!truncated && !r.cut);
        assert_eq!(columns[0].label, "id");
        assert_eq!(columns[0].numeric, Some(true));
        assert_eq!(columns[1].numeric, None);
        assert_eq!(rows[1], vec![json!("2"), Value::Null]);
        assert_eq!(rows[2], vec![json!("10"), json!("")]);
    }

    #[test]
    fn a_long_table_is_cut_but_counted() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("r.csv");
        let mut s = String::from("n\n");
        for i in 0..(crate::runs::MAX_ROWS + 5) {
            s.push_str(&format!("{i}\n"));
        }
        std::fs::write(&p, s).unwrap();
        let r = read(&p, &o(json!({ "type": "table" }))).unwrap();
        let RunOutput::Table { rows, total, truncated, .. } = r.output else { panic!() };
        assert_eq!(total as usize, crate::runs::MAX_ROWS + 5);
        assert_eq!(rows.len(), crate::runs::MAX_ROWS);
        assert!(truncated && r.cut);
    }

    #[test]
    fn ragged_records_unknown_keys_and_mismatched_columns_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("r.csv");
        std::fs::write(&p, "a,b\n1\n").unwrap();
        assert!(read(&p, &o(json!({ "type": "table" }))).is_err());
        std::fs::write(&p, "a,b\n1,2\n").unwrap();
        assert!(read(&p, &o(json!({ "type": "table", "rows": [] }))).is_err());
        assert!(read(&p, &o(json!({ "type": "link" }))).is_err());
        let cols = json!([{ "key": "x", "label": "X" }]);
        assert!(read(&p, &o(json!({ "type": "table", "columns": cols }))).is_err());
        let cols = json!([{ "key": "x", "label": "X" }, { "key": "y", "label": "Y" }]);
        let r = read(&p, &o(json!({ "type": "table", "header": false, "columns": cols }))).unwrap();
        let RunOutput::Table { total, columns, .. } = r.output else { panic!() };
        assert_eq!((total, columns[1].label.as_str()), (2, "Y"));
    }

    #[test]
    fn round17_a_file_output_keeps_its_appearance_and_tone_column() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("r.csv");
        std::fs::write(&p, "stream,line\nstderr,x\n").unwrap();
        let r = read(&p, &o(json!({ "type": "table", "appearance": "terminal", "toneColumn": "c0", "lineColumn": "c1" }))).unwrap();
        let RunOutput::Table { appearance, tone_column, line_column, .. } = r.output else { panic!() };
        assert_eq!(appearance, Some(TextAppearance::Terminal));
        assert_eq!((tone_column.as_deref(), line_column.as_deref()), (Some("c0"), Some("c1")));
        assert!(read(&p, &o(json!({ "type": "table", "appearance": "neon" }))).is_err());
        assert!(read(&p, &o(json!({ "type": "table", "toneColumn": 3 }))).is_err());
        let r = read(&p, &o(json!({ "type": "text", "appearance": "terminal" }))).unwrap();
        let RunOutput::Text { appearance, line_tones, .. } = r.output else { panic!() };
        assert_eq!((appearance, line_tones), (Some(TextAppearance::Terminal), None));
    }

    #[test]
    fn text_is_cut_at_a_character_boundary() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.txt");
        std::fs::write(&p, "中".repeat(MAX_TEXT_BYTES / 3 + 2)).unwrap();
        let r = read(&p, &o(json!({ "type": "text" }))).unwrap();
        let RunOutput::Text { text, .. } = r.output else { panic!() };
        assert!(text.len() <= MAX_TEXT_BYTES && text.ends_with('中'));
    }
}

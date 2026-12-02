//! `run.export`: a run's table written to a CSV file outside the data folder, or its file output as it is (D567).

use std::io::Write as _;

use onedesk_protocol::*;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::pipeline::{Actor, Command};
use crate::store;
use crate::util::*;
use crate::workspace_transfer::write_failed;

/// RFC 4180: quoted when it holds a comma, quote or line break; quotes doubled.
pub fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn cell_text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(other) => other.to_string(),
    }
}

/// Creates `path` (an existing file is refused) with `content`, synced; removed again when the write fails.
fn write_new(path: &std::path::Path, content: &[u8]) -> KResult<()> {
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            invalid("exists")
        } else {
            write_failed(e)
        }
    })?;
    if let Err(e) = f.write_all(content).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(path);
        return Err(write_failed(e));
    }
    Ok(())
}

impl Inner {
    pub async fn run_export(&self, p: RunExportParams) -> KResult<RunExportResult> {
        if p.format != "csv" && p.format != "file" {
            return Err(invalid("badFormat"));
        }
        let run = self.read(|c| store::run_get(c, &p.run))?.ok_or_else(|| not_found("run"))?;
        if let Err(e) = self.read(|c| Ok(crate::policy::check(c, crate::policy::NO_EXPORT, run.env_id.as_deref())))? {
            self.refused("run.export", &p.run, e.clone()).await;
            return Err(e);
        }
        if run.status == "running" {
            return Err(invalid("notFinished"));
        }
        // Review #10: a result that was cleared is not "not a table".
        // Stage 4.5c (D566): a “not kept” output is exported from the copy in memory, straight to where the person
        // chose (it is not written into the workspace).
        let held = || self.ephemeral.lock().unwrap().iter().find(|(id, _)| id == &p.run).map(|(_, v)| v.clone());
        let Some(raw) = run.output.clone().filter(|o| !o.is_null()).or_else(held) else { return Err(invalid("noOutput")) };
        let out = serde_json::from_value::<RunOutput>(raw).map_err(|_| invalid("notTable"))?;
        // D567: a file output is written as it is, from beside the run or from memory.
        if let RunOutput::File { name, media_type, bytes } = &out {
            if p.format != "file" {
                return Err(invalid("notTable"));
            }
            let path = self.outside_path(&p.path)?;
            let content = match crate::datafile::kept_file(&self.ws.dir, &p.run) {
                Some(f) => std::fs::read(f).map_err(internal)?,
                None => self.held_files.lock().unwrap().iter().find(|(id, _)| id == &p.run).map(|(_, c)| c.clone()).ok_or_else(|| invalid("noOutput"))?,
            };
            write_new(&path, &content)?;
            let shown = path.to_string_lossy().into_owned();
            let summary = json!({ "format": "file", "name": name, "mediaType": media_type, "bytes": bytes });
            self.execute(Actor::User, Command::Audit { op: "run.export".into(), object: p.run.clone(), summary }).await?;
            return Ok(RunExportResult { path: shown, rows: 0 });
        }
        if p.format != "csv" {
            return Err(invalid("notFile"));
        }
        let RunOutput::Table { columns, rows, .. } = out else { return Err(invalid("notTable")) };
        let path = self.outside_path(&p.path)?;
        let mut text = String::from("\u{feff}");
        let line = |cells: Vec<String>| cells.iter().map(|c| csv_field(c)).collect::<Vec<_>>().join(",") + "\r\n";
        text.push_str(&line(columns.iter().map(|c| c.label.clone()).collect()));
        let mut count = rows.len();
        match crate::datafile::kept(&self.ws.dir, &p.run) {
            // X2 (round 15): a table cut from a data file is exported whole from the kept copy.
            Some((full, header)) => {
                let f = std::fs::File::open(&full).map_err(internal)?;
                let mut rd = crate::datafile::CsvReader::new(f);
                if header {
                    rd.record().map_err(internal)?;
                }
                count = 0;
                while let Some(rec) = rd.record().map_err(internal)? {
                    if rec.len() == 1 && rec[0].is_none() {
                        continue;
                    }
                    count += 1;
                    text.push_str(&line((0..columns.len()).map(|i| rec.get(i).cloned().flatten().unwrap_or_default()).collect()));
                }
            }
            None => {
                for r in &rows {
                    // Review #10: as many fields as the header, cut or padded.
                    text.push_str(&line((0..columns.len()).map(|i| cell_text(r.get(i))).collect()));
                }
            }
        }
        write_new(&path, text.as_bytes())?;
        let shown = path.to_string_lossy().into_owned();
        let summary = json!({ "rows": count, "format": "csv" });
        self.execute(Actor::User, Command::Audit { op: "run.export".into(), object: p.run.clone(), summary }).await?;
        Ok(RunExportResult { path: shown, rows: count as u32 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_fields_are_quoted_only_when_needed() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("two\nlines"), "\"two\nlines\"");
        assert_eq!(csv_field("cr\r"), "\"cr\r\"");
        assert_eq!(cell_text(Some(&json!(1.5))), "1.5");
        assert_eq!(cell_text(Some(&json!(null))), "");
        assert_eq!(cell_text(Some(&json!(true))), "true");
    }
}

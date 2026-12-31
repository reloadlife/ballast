//! Folder lists as CSV or JSON files, the same ones the app exports.

use std::io::Write;

use serde::{Deserialize, Serialize};

use crate::index::DirRow;
use crate::{Error, Result, dates, format, growth};

/// One folder in an exported list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportRow {
    /// Allocated bytes, as `du` counts them. Not measured when `locked`.
    pub bytes: i64,
    /// Newest change anywhere inside, ISO 8601; None when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<String>,
    /// Ballast couldn't read this folder, so `bytes` isn't its real size.
    pub locked: bool,
    pub name: String,
    /// Display path.
    pub path: String,
    /// Fraction of the listed folder, or of everything measured.
    pub share: f64,
    /// `bytes` the way Ballast shows it ("1.2 GB").
    pub size: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Csv,
    Json,
}

const CSV_HEADER: [&str; 7] = ["path", "name", "bytes", "size", "share", "last_modified", "locked"];

impl ExportRow {
    pub fn new(path: &str, row: &DirRow, whole: i64) -> Self {
        Self {
            path: path.to_owned(),
            name: growth::name(path),
            bytes: row.total,
            size: format::bytes(row.total),
            share: if whole > 0 { row.total as f64 / whole as f64 } else { 0.0 },
            last_modified: (row.newest > 0).then(|| dates::to_iso(row.newest)),
            locked: row.err != 0,
        }
    }

    fn csv(&self) -> String {
        let (bytes, share) = (self.bytes.to_string(), format!("{:.4}", self.share));
        let modified = self.last_modified.as_deref().unwrap_or("");
        line(&[
            &self.path,
            &self.name,
            &bytes,
            &self.size,
            &share,
            modified,
            if self.locked { "true" } else { "false" },
        ])
    }
}

/// RFC 4180: fields with a comma, quote or line break are quoted, and quotes
/// inside are doubled. Folder names can contain all three.
fn field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

fn line(fields: &[&str]) -> String {
    fields.iter().map(|f| field(f)).collect::<Vec<_>>().join(",")
}

/// CSV is a header and one line for each row, CRLF-terminated as the RFC
/// asks; JSON is an array.
pub fn write(rows: &[ExportRow], format: Format, mut to: impl Write) -> Result<()> {
    match format {
        Format::Csv => {
            write!(to, "{}\r\n", line(&CSV_HEADER))?;
            for row in rows {
                write!(to, "{}\r\n", row.csv())?;
            }
        }
        Format::Json => {
            serde_json::to_writer_pretty(&mut to, rows).map_err(|e| Error::other(e.to_string()))?;
            writeln!(to)?;
        }
    }
    Ok(to.flush()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quotes_only_what_needs_it() {
        for (value, expected) in [
            ("plain", "plain"),
            ("a,b", "\"a,b\""),
            ("say \"hi\"", "\"say \"\"hi\"\"\""),
            ("two\nlines", "\"two\nlines\""),
            ("cr\rhere", "\"cr\rhere\""),
        ] {
            assert_eq!(field(value), expected);
        }
        assert_eq!(line(&["a", "b,c", ""]), "a,\"b,c\",");
    }

    #[test]
    fn a_document_has_a_header_and_one_line_per_folder() {
        let row = |name: &str, total, err, newest| DirRow {
            id: 2,
            parent: Some(1),
            name: name.into(),
            own: 0,
            own_files: 0,
            total,
            files: 0,
            err,
            newest,
        };
        let odd = row("odd, \"name\"", 512 << 20, 0, 1_700_000_000);
        let rows = [
            ExportRow::new("/Users/me/odd, \"name\"", &odd, 1 << 30),
            ExportRow::new("/Users/me/Locked", &row("Locked", 0, 13, 0), 1 << 30),
        ];
        let text = |format| {
            let mut out = Vec::new();
            write(&rows, format, &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        let csv = text(Format::Csv);
        let lines: Vec<&str> = csv.split("\r\n").collect();
        assert_eq!(lines[0], "path,name,bytes,size,share,last_modified,locked");
        assert!(
            lines[1].starts_with("\"/Users/me/odd, \"\"name\"\"\",\"odd, \"\"name\"\"\",536870912,"),
            "{}",
            lines[1]
        );
        assert!(lines[1].ends_with(",0.5000,2023-11-14T22:13:20Z,false"), "{}", lines[1]);
        assert!(lines[2].ends_with(",0.0000,,true"));
        assert!(lines.len() == 4 && lines[3].is_empty());
        let json = text(Format::Json);
        assert!(json.contains("\"lastModified\"") && json.contains("/Users/me/Locked"));
        assert_eq!(serde_json::from_str::<Vec<ExportRow>>(&json).unwrap(), rows);
    }
}

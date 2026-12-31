use std::io::{IsTerminal, Write};

use ballast_core::index::DirRow;
use ballast_core::scan::ScanStatus;
use ballast_core::{dates, format};
use serde::Serialize;

/// Where answers go: text for people, or JSON for programs.
pub struct Output {
    pub json: bool,
}

impl Output {
    /// One answer. Its JSON has sorted snake_case keys and nothing else is
    /// printed beside it.
    pub fn show<T: Serialize>(&self, answer: &T, text: impl FnOnce(&T)) -> ballast_core::Result<()> {
        if self.json {
            let error = |e: serde_json::Error| ballast_core::Error::other(e.to_string());
            // Through a `Value`, whose maps are sorted.
            let value = serde_json::to_value(answer).map_err(error)?;
            println!("{}", serde_json::to_string_pretty(&value).map_err(error)?);
        } else {
            text(answer);
        }
        Ok(())
    }

    /// One answer of many: JSON on a line of its own.
    pub fn line<T: Serialize>(&self, answer: &T) -> ballast_core::Result<()> {
        let value = serde_json::to_value(answer).map_err(|e| ballast_core::Error::other(e.to_string()))?;
        println!("{value}");
        Ok(())
    }

    /// Without a message the answer has said it already.
    pub fn fail(&self, message: &str) {
        if message.is_empty() {
        } else if self.json {
            println!("{}", serde_json::json!({ "error": message }));
        } else {
            eprintln!("{message}");
        }
    }

    /// Progress on one line, only when someone is watching.
    pub fn progress(&self, status: &ScanStatus) {
        if self.json || !std::io::stderr().is_terminal() {
            return;
        }
        let walk = status
            .walk
            .as_ref()
            .map(|w| format!(" {} folders, {}", format::count(w.dirs as i64), format::bytes(w.bytes)));
        let _ = write!(std::io::stderr(), "\r{}{}\x1b[K", status.title, walk.unwrap_or_default());
    }

    pub fn end_progress(&self) {
        if !self.json && std::io::stderr().is_terminal() {
            let _ = write!(std::io::stderr(), "\r\x1b[K");
        }
    }
}

/// A size, right-aligned in its column.
pub fn size(bytes: i64) -> String {
    format!("{:>10}", format::bytes(bytes))
}

/// Unix seconds as JSON's date text; None for "unknown" (0).
pub fn date(seconds: i64) -> Option<String> {
    (seconds > 0).then(|| dates::to_iso(seconds))
}

pub fn scanned(at: Option<i64>) -> String {
    at.map_or_else(|| "Not scanned yet.".into(), |at| format!("Scanned {}.", dates::ago(at)))
}

/// A folder in an answer.
#[derive(Serialize)]
pub struct Folder {
    pub path: String,
    pub bytes: i64,
    pub size: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_changed: Option<String>,
    /// It couldn't be read, so `bytes` isn't its real size.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}

impl Folder {
    pub fn new(path: &str, row: &DirRow) -> Self {
        Self {
            path: path.to_owned(),
            bytes: row.total,
            size: format::bytes(row.total),
            last_changed: date(row.newest),
            locked: row.err != 0,
        }
    }

    pub fn print(&self) {
        println!("{}  {}{}", size(self.bytes), self.path, if self.locked { " (couldn't be read)" } else { "" });
    }
}

//! What the System Data page says, for both apps.

use ballast_core::format;
use ballast_core::open_deleted::Holder;
use ballast_core::system_data::{Part, Report};

use super::engine::CAN_SCAN_AS_ADMIN;
use super::text::{self, plural};

pub const NOTE: &str =
    "Everything outside your home folder and the apps. Ballast doesn't clean it: each part says what does.";
pub const READING: &str =
    if cfg!(windows) { "Adding it up. Windows can take a quarter of a minute." } else { "Adding it up…" };

pub const MEASURE: &str = "Measure Locked Folders…";
pub const MEASURE_HINT: &str = "The system asks for an administrator's password. Ballast only reads them";

pub const OPEN: &str = "Deleted, but still open";
pub const OPEN_NOTE: &str =
    "Their space comes back once these programs quit. Other accounts' programs can't be looked into.";
pub const NONE_OPEN: &str = "No program of yours holds much space in deleted files.";

pub fn title(report: Option<&Report>) -> String {
    report.map_or("System Data".into(), |report| format!("System Data, {}", format::bytes(report.total)))
}

/// Whether there's something an administrator could measure, given how many
/// folders the last scan couldn't read.
pub fn can_measure(locked: usize) -> bool {
    CAN_SCAN_AS_ADMIN && locked > 0
}

/// A part, or a program, as people read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub icon: &'static str,
    pub name: String,
    pub lines: Vec<String>,
    pub size: String,
    /// The folder to look into, when it is one.
    pub path: Option<String>,
}

/// The folders, and then what only the system's own tools know about.
pub fn parts(report: &Report) -> Vec<Row> {
    let row = |part: &Part| Row {
        icon: if part.path.is_some() { "folder" } else { "info" },
        name: part.name.clone(),
        lines: part.path.as_deref().map(text::path).into_iter().chain([part.detail.clone()]).collect(),
        size: format::bytes(part.bytes),
        path: part.path.clone(),
    };
    report.folders.iter().chain(&report.volumes).map(row).collect()
}

/// Programs that hold deleted files. None on Windows, which doesn't let a
/// file go while a program has it open.
pub fn open_files(report: &Report) -> Option<Vec<Row>> {
    let row = |holder: &Holder| Row {
        icon: "file",
        name: holder.name.clone(),
        lines: vec![format!("{}, process {}", plural(holder.files, "file"), holder.pid)],
        size: format::bytes(holder.bytes),
        path: None,
    };
    (!cfg!(windows)).then(|| report.open_deleted.iter().map(row).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_say_where_they_are_and_what_cleans_them() {
        let part = |name: &str, bytes, path: Option<&str>| Part {
            name: name.into(),
            detail: "What it is.".into(),
            bytes,
            path: path.map(str::to_owned),
        };
        let report = Report {
            total: 5_000_000_000,
            folders: vec![part("System logs", 2_000_000_000, Some("/var/log")), part("Not measured", 1, None)],
            volumes: vec![part("Snapshots", 3_000_000_000, None)],
            open_deleted: vec![Holder { pid: 7, name: "player".into(), bytes: 90_000_000, files: 2 }],
            ..Report::default()
        };
        assert_eq!((title(None), title(Some(&report))), ("System Data".into(), "System Data, 5 GB".into()));
        let parts = parts(&report);
        assert_eq!(parts.iter().map(|row| row.icon).collect::<Vec<_>>(), ["folder", "info", "info"]);
        assert_eq!(parts[0].lines, [text::path("/var/log"), "What it is.".into()]);
        assert_eq!((parts[2].lines.len(), parts[2].size.as_str(), &parts[2].path), (1, "3 GB", &None));

        let open = open_files(&report);
        assert_eq!(open.is_none(), cfg!(windows));
        assert!(open.is_none_or(|open| open[0].lines == ["2 files, process 7"]));
        assert!(!can_measure(0) && can_measure(3) != cfg!(windows));
    }
}

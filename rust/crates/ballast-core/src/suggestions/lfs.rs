//! Git LFS keeps every version of every big file a repository checked out.

use super::{Context, found};
use crate::catalog::{Category, CleanAction, Found, quoted};
use crate::paths::{self, join};

const FLOOR: i64 = 50 << 20;

pub(super) fn source(context: &Context) -> Vec<Found> {
    find(context, FLOOR)
}

pub(super) fn find(context: &Context, floor: i64) -> Vec<Found> {
    let db = &context.reader.db;
    let row = |lfs: &crate::index::DirRow| {
        let git = db.row(lfs.parent?).ok()?.filter(|r| r.name == ".git")?;
        let repository = db.row(git.parent?).ok()??;
        let objects = db.child(lfs.id, "objects").ok()?.filter(|r| r.err == 0 && r.total >= floor)?;
        let folder = context.reader.path_of(&repository).ok()?;
        if names_a_program(&join(&folder, ".git/config")) {
            return None;
        }
        let command = format!("git -C {} lfs prune --verify-remote", quoted(&folder, context.system)?);
        let name = format!("Git LFS cache ({})", repository.name);
        let path = join(&folder, ".git/lfs/objects");
        Some(found(name, path, Category::Developer, CleanAction::Command(command), &objects))
    };
    let rows = db.rows_named(["lfs"]).unwrap_or_default();
    rows.iter().filter(|r| r.err == 0 && r.total >= floor).filter_map(row).collect()
}

/// Whether a repository's own settings could make Git start a program of
/// their choosing. Such a folder may be someone else's, so its commands are
/// left to whoever knows it. So is one whose settings can't be read.
fn names_a_program(config: &str) -> bool {
    const SECTIONS: [&str; 5] = ["[alias", "[credential", "[include", "[lfs \"customtransfer", "[lfs \"extension"];
    const KEYS: [&str; 8] =
        ["sshcommand", "askpass", "fsmonitor", "hookspath", "gitproxy", "uploadpack", "receivepack", "vcs"];
    let Ok(text) = std::fs::read_to_string(paths::native(config)) else { return paths::exists(config) };
    text.lines().map(|l| l.trim().to_lowercase()).any(|line| {
        // A key can follow its section on one line.
        let key = line.rsplit(']').next().unwrap_or("").trim_start();
        SECTIONS.iter().any(|s| line.starts_with(s))
            || KEYS.iter().any(|k| key.starts_with(k))
            || line.contains("ext::")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repository_cannot_choose_what_runs() {
        let dir = tempfile::tempdir().unwrap();
        let file = paths::from_native(&dir.path().join("config")).unwrap();
        assert!(!names_a_program(&file), "no settings of its own");
        for (text, expected) in [
            (
                "[core]\n\tbare = false\n[filter \"lfs\"]\n\tclean = git-lfs clean -- %f\n[remote \"origin\"]\n\turl = git@x:y\n",
                false,
            ),
            ("[core]\n\tsshCommand = evil", true),
            ("[core] fsmonitor = evil", true),
            ("[Alias]\n\tlfs = !evil", true),
            ("[credential \"https://x\"]\n\thelper = !evil", true),
            ("[remote \"origin\"]\n\turl = ext::sh -c evil", true),
        ] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(names_a_program(&file), expected, "{text}");
        }
    }
}

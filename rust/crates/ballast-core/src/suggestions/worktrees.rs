//! Folders where coding agents and editors check out a Git worktree for each
//! task: ~/.codex/worktrees, <repo>/.claude/worktrees, <repo>/.worktrees.
//! Every checkout brings its own dependencies and build output, and agents
//! rarely remove them. Git has to, so there's nothing to clean here.

use super::Context;
use crate::catalog::{Category, Found, Target};
use crate::paths;

const FLOOR: i64 = 10 << 20;

/// A repository's own `.git/worktrees` is Git's bookkeeping and not here.
const TOOLS: [(&str, &str); 12] = [
    (".claude", "Claude Code"),
    (".codex", "Codex"),
    (".cursor", "Cursor"),
    (".t3", "T3 Code"),
    (".grok", "Grok"),
    (".superset", "Superset"),
    ("superpowers", "Superpowers"),
    (".conductor", "Conductor"),
    (".windsurf", "Windsurf"),
    (".gemini", "Gemini"),
    (".opencode", "opencode"),
    (".kiro", "Kiro"),
];

pub(super) fn source(context: &Context) -> Vec<Found> {
    find(context, FLOOR)
}

pub(super) fn find(context: &Context, floor: i64) -> Vec<Found> {
    let db = &context.reader.db;
    let row = |row: &crate::index::DirRow| {
        let parent = db.row(row.parent?).ok()??;
        let path = context.reader.path_of(row).ok()?;
        let name = if row.name == ".worktrees" {
            db.child(parent.id, ".git").ok()??;
            format!("Worktrees in {}", parent.name)
        } else {
            let (_, tool) = TOOLS.iter().find(|(folder, _)| *folder == parent.name)?;
            let owner = paths::parent(paths::parent(&path)?)?;
            if owner == context.home || paths::parent(owner).is_none() {
                format!("{tool} worktrees")
            } else {
                format!("{tool} worktrees in {}", paths::name(owner))
            }
        };
        Some(Found::new(Target::new(name, path, Category::Developer, None), row.total).newest(row.newest))
    };
    let rows = db.rows_named(["worktrees", ".worktrees"]).unwrap_or_default();
    rows.iter().filter(|r| r.err == 0 && r.total >= floor).filter_map(row).collect()
}

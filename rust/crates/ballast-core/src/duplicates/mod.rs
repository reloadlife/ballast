//! Large files with the same contents, found with as little reading as
//! possible: the index says which are the same size, a few blocks of each
//! rule most of those out, and what still matches is read side by side by one
//! thread, each file dropped where it first differs.

mod contents;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};

use rustc_hash::FxHashMap;

use crate::catalog::{Catalog, CleanAction};
use crate::cleaner::{Cleaner, Outcome, PlanItem};
use crate::history::{Origin, TrashLog};
use crate::reader::BigFile;
use crate::safety::{Level, Rules};
use crate::sharing::{Sharing, Volume};
use crate::suggestions::Suggestion;
use crate::sync::CancelFlag;
use crate::system::System;
use crate::{Error, Result, paths, platform, temporary, trash};

pub use contents::Stamp;

/// One copy among files with the same contents.
#[derive(Debug, Clone, PartialEq)]
pub struct Copy {
    /// Display path.
    pub path: String,
    /// Allocated on disk.
    pub bytes: i64,
    /// Unix seconds.
    pub modified: i64,
    pub sharing: Option<Sharing>,
    /// It's somewhere a cleanup may empty (see [`cleaned_places`]), so it
    /// can't be the last one.
    pub may_be_cleaned: bool,
    /// What the file was when its contents were compared.
    pub stamp: Stamp,
}

impl Copy {
    /// Bytes deleting this copy alone would free: none while the file has
    /// another name.
    pub fn private_bytes(&self) -> i64 {
        if self.stamp.identity.links > 1 {
            return 0;
        }
        self.sharing.map_or(self.bytes, |s| s.private_bytes.min(self.bytes))
    }

    pub fn is_in_trash(&self) -> bool {
        is_in_trash(&self.path)
    }

    /// Whether a copy here is there to stay.
    fn is_lasting(&self) -> bool {
        !self.may_be_cleaned && !self.is_in_trash()
    }

    /// Copies in Downloads or on the Desktop are the likely strays; the
    /// default keeps one that's somewhere on purpose.
    fn is_stray(&self, home: &str) -> bool {
        !self.is_lasting()
            || ["Downloads", "Desktop"].iter().any(|f| paths::is_inside(&self.path, &paths::join(home, f)))
    }
}

/// Any system's Trash, on any drive.
fn is_in_trash(path: &str) -> bool {
    let names = [".Trash", ".Trashes", "$Recycle.Bin"];
    path.split('/').any(|p| names.iter().any(|n| p.eq_ignore_ascii_case(n)) || p.starts_with(".Trash-"))
        || paths::is_inside(path, &trash::home())
}

/// Whether something is where a cleanup may take it: a known location or a
/// suggestion of any kind, what tools make again, build output, temporary
/// files. A copy kept there would go with the next one, and be the last.
pub fn cleaned_places<'a>(
    rules: &'a Rules,
    catalog: &'a Catalog,
    list: &'a [Suggestion],
) -> impl Fn(&str) -> bool + 'a {
    let listed = catalog.targets.iter().filter(|t| t.action.is_some()).map(|t| &t.path);
    let temporary = temporary::shared_roots(rules.system).iter().copied().chain([rules.temporary.as_str()]);
    let places = listed.map(String::as_str).chain(list.iter().map(|s| s.item.path.as_str())).chain(temporary);
    // What holds the whole home folder says nothing about what's in it.
    let places: Vec<&str> = places.filter(|p| !p.is_empty() && !rules.within(&rules.home, p)).collect();
    move |path| {
        places.iter().any(|place| rules.within(path, place))
            || rules.known(path).is_some_and(|known| known.level() == Level::Safe)
            || std::iter::successors(Some(path), |p| paths::parent(p)).any(|p| rules.build_output(p).is_some())
    }
}

/// Files with the same contents.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// The one to keep first: the oldest that's somewhere on purpose.
    pub copies: Vec<Copy>,
    /// Logical size of each copy.
    pub size: i64,
    /// SHA-256 of the contents, in hex.
    pub hash: String,
}

/// Untouched clones of each other share all their storage; every other copy
/// is a unit of its own.
#[derive(PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Unit<'a> {
    Clone(u64),
    File(&'a str),
}

impl Group {
    pub fn new(mut copies: Vec<Copy>, size: i64, hash: String, home: &str) -> Self {
        copies.sort_by_cached_key(|c| {
            (!c.is_lasting(), c.is_stray(home), c.modified, c.path.chars().count(), c.path.clone())
        });
        Self { copies, size, hash }
    }

    /// None when every copy is somewhere a cleanup may take it: then there's
    /// nothing to suggest removing.
    pub fn suggested_keep(&self) -> Option<&str> {
        self.copies.first().filter(|c| c.is_lasting()).map(|c| c.path.as_str())
    }

    /// What removing every copy but the suggested one frees.
    pub fn suggested_saving(&self) -> i64 {
        self.suggested_keep().map_or(0, |kept| self.reclaimable(kept))
    }

    fn unit<'a>(&self, copy: &'a Copy) -> Unit<'a> {
        let clone = copy.sharing.filter(|s| s.shares_all && s.clone_count != Some(1)).and_then(|s| s.clone_id);
        clone.map_or(Unit::File(&copy.path), Unit::Clone)
    }

    /// Every copy is one clone: there's nothing to gain.
    pub fn shares_storage(&self) -> bool {
        let first = self.unit(&self.copies[0]);
        self.copies.iter().all(|c| self.unit(c) == first)
    }

    /// What removing every copy but `kept` frees, copy by copy. A clone whose
    /// storage only copies being removed use frees it once, counted on the
    /// first of them; if something else may still use it, it frees only its
    /// own changed blocks.
    pub fn freed(&self, kept: &str) -> HashMap<&str, i64> {
        let Some(keep) = self.copies.iter().find(|c| c.path == kept) else { return HashMap::new() };
        let kept_unit = self.unit(keep);
        let mut units: BTreeMap<Unit, Vec<&Copy>> = BTreeMap::new();
        for copy in self.copies.iter().filter(|c| c.path != kept) {
            units.entry(self.unit(copy)).or_default().push(copy);
        }
        let mut freed = HashMap::new();
        for (unit, members) in units {
            let users = members[0].sharing.and_then(|s| s.clone_count);
            let is_whole = matches!(unit, Unit::Clone(_)) && unit != kept_unit && users == Some(members.len() as u32);
            for (i, member) in members.into_iter().enumerate() {
                let bytes = match i {
                    _ if !is_whole => member.private_bytes(),
                    0 => member.bytes,
                    _ => 0,
                };
                freed.insert(member.path.as_str(), bytes);
            }
        }
        freed
    }

    pub fn reclaimable(&self, kept: &str) -> i64 {
        self.freed(kept).values().sum()
    }

    /// Why `path` can't go while `kept` stays, looking at both files now.
    fn check(&self, kept: &str, path: &str) -> std::result::Result<(), String> {
        let find = |path: &str| self.copies.iter().find(|c| c.path == path);
        let problem = match (find(kept), find(path)) {
            (Some(keep), _) if keep.is_in_trash() => "The copy to keep is in the Trash, and would go with it.",
            (None, _) | (_, None) => "It isn't one of these copies.",
            (Some(keep), Some(copy))
                if copy.path == keep.path || copy.stamp.identity.is_same_file(&keep.stamp.identity) =>
            {
                "That's the copy to keep."
            }
            (Some(keep), Some(copy)) if keep.may_be_cleaned && !copy.may_be_cleaned => {
                "The copy to keep is where a cleanup may take it, and it would be the last one. Keep this one instead."
            }
            (_, Some(copy)) if copy.is_in_trash() => "It's already in the Trash.",
            (_, Some(copy)) if !copy.stamp.still_describes(&copy.path) => {
                "It changed since it was compared. Look for duplicates again."
            }
            (Some(keep), _) if !keep.stamp.still_describes(&keep.path) => {
                "The copy to keep changed or is gone, so this one stays. Look for duplicates again."
            }
            _ => return Ok(()),
        };
        Err(problem.to_owned())
    }
}

/// What someone decided about one group.
pub struct Choice<'a> {
    pub group: &'a Group,
    pub kept: &'a str,
    pub remove: Vec<PlanItem>,
}

/// Moves chosen copies to the Trash. Right before each one goes, both it and
/// the kept copy have to be the very files whose contents were compared,
/// untouched since: so there's always one left. Also says why when it had to
/// stop because the log couldn't be written.
pub fn remove<'a>(
    choices: &'a [Choice<'a>],
    mut cleaner: Cleaner<'a>,
    log: &TrashLog,
    each: impl FnMut(&PlanItem, Option<&Outcome>),
) -> (Vec<Outcome>, Option<String>) {
    // A copy is someone's own file, not a cache: always with a way back.
    cleaner.permanently = false;
    cleaner.check = Some(Box::new(move |item| {
        // Every group that has it must agree, and one has to.
        let mut groups = choices.iter().filter(|c| c.remove.iter().any(|i| i.path == item.path)).peekable();
        if item.action != CleanAction::Remove || groups.peek().is_none() {
            return Err("It isn't one of these copies.".into());
        }
        groups.try_for_each(|c| c.group.check(c.kept, &item.path))
    }));
    let items: Vec<PlanItem> = choices.iter().flat_map(|c| c.remove.iter().cloned()).collect();
    cleaner.clean_logged(&items, Origin::Person, log, each)
}

#[derive(Debug, Default)]
pub struct Report {
    /// Largest saving first, with the suggested copy kept.
    pub groups: Vec<Group>,
    /// Sets of copies that are already clones of one another.
    pub cloned: Vec<Group>,
    /// Files left out because they're another name for a listed file.
    pub hard_links: usize,
    /// Files left out because they're in a protected place.
    pub protected_files: usize,
    /// Files looked at.
    pub checked: usize,
}

impl Report {
    pub fn reclaimable(&self) -> i64 {
        self.groups.iter().map(Group::suggested_saving).sum()
    }

    /// What was left out, and why.
    pub fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        let some = |count: usize, one: &str, many: &str| format!("{count} {}", if count == 1 { one } else { many });
        if !self.cloned.is_empty() {
            let copies: usize = self.cloned.iter().map(|g| g.copies.len()).sum();
            notes.push(format!(
                "{} of copies ({copies} files) already share storage{}, so removing them wouldn't free anything.",
                some(self.cloned.len(), "set", "sets"),
                if System::CURRENT == System::Mac { " as APFS clones" } else { "" }
            ));
        }
        if self.hard_links > 0 {
            let links = some(self.hard_links, "hard link is", "hard links are");
            notes.push(format!("{links} another name for a file listed once, not a copy."));
        }
        if self.protected_files > 0 {
            let files = some(self.protected_files, "file is", "files are");
            let they = if self.protected_files == 1 { "it wasn't" } else { "they weren't" };
            notes.push(format!(
                "{files} where Ballast doesn't clean (outside your home folder, apps' data, Photos, version history), so {they} compared."
            ));
        }
        notes
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stage {
    /// A few blocks of files with one size.
    #[default]
    Comparing,
    /// The whole of those that still match.
    Reading,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub stage: Stage,
    pub files: usize,
    pub total_files: usize,
    pub bytes: i64,
    pub total_bytes: i64,
}

/// A file that's still in the running.
struct Candidate<'a> {
    file: &'a BigFile,
    stamp: Stamp,
}

/// Compares the index's large files. One thread, whatever the disk: on a
/// spinning one, reading two at once makes the head seek, and elsewhere
/// nobody should notice this running.
pub fn find(
    files: &[BigFile],
    is_protected: impl Fn(&str) -> bool,
    may_be_cleaned: impl Fn(&str) -> bool,
    home: &str,
    cancel: &CancelFlag,
    mut progress: impl FnMut(Progress),
) -> Result<Report> {
    let _stay = platform::CloudFilesStay::on_this_thread();
    let allowed: Vec<&BigFile> = files.iter().filter(|f| !is_protected(&f.path)).collect();
    let mut report = Report { protected_files: files.len() - allowed.len(), checked: files.len(), ..Report::default() };

    // Biggest first: what's found early is what's worth the most.
    let mut by_size: BTreeMap<std::cmp::Reverse<i64>, Vec<&BigFile>> = BTreeMap::new();
    for file in allowed {
        by_size.entry(std::cmp::Reverse(file.row.file.size)).or_default().push(file);
    }
    let mut candidates: Vec<Vec<Candidate>> = Vec::new();
    for mut group in by_size.into_values().filter(|g| g.len() > 1) {
        group.sort_by(|a, b| a.path.cmp(&b.path));
        let mut unique: Vec<Candidate> = Vec::new();
        for file in group {
            // Still there, still that size, and once for each file on disk.
            let Some(stamp) = Stamp::of(&file.path).filter(|s| s.size as i64 == file.row.file.size) else { continue };
            if unique.iter().any(|c| c.stamp.identity.is_same_file(&stamp.identity)) {
                report.hard_links += 1;
            } else {
                unique.push(Candidate { file, stamp });
            }
        }
        if unique.len() > 1 {
            candidates.push(unique);
        }
    }

    let mut status = Progress { total_files: candidates.iter().map(Vec::len).sum(), ..Progress::default() };
    progress(status);
    let mut matching: Vec<Vec<Candidate>> = Vec::new();
    for group in candidates {
        let mut by_sample: FxHashMap<[u8; 32], Vec<Candidate>> = FxHashMap::default();
        for candidate in group {
            if cancel.is_set() {
                return Err(Error::Cancelled);
            }
            if let Some(sample) = contents::sample(&candidate.file.path, &candidate.stamp) {
                by_sample.entry(sample).or_default().push(candidate);
            }
            status.files += 1;
            progress(status);
        }
        let mut same: Vec<Vec<Candidate>> = by_sample.into_values().filter(|g| g.len() > 1).collect();
        same.sort_by(|a, b| a[0].file.path.cmp(&b[0].file.path));
        matching.extend(same);
    }

    let size = |group: &[Candidate]| group.iter().map(|c| c.stamp.size as i64).sum::<i64>();
    status = Progress {
        stage: Stage::Reading,
        total_files: matching.iter().map(Vec::len).sum(),
        total_bytes: matching.iter().map(|g| size(g)).sum(),
        ..Progress::default()
    };
    progress(status);
    let mut groups = Vec::new();
    for group in matching {
        let before = status.bytes;
        let paths: Vec<(&str, &Stamp)> = group.iter().map(|c| (c.file.path.as_str(), &c.stamp)).collect();
        let piece = contents::piece(&group[0].file.path, group.len());
        let sets = contents::compare(&paths, piece, cancel, |read| {
            status.bytes += read;
            progress(status);
        })?;
        // Files dropped early still count as done.
        status.bytes = before + size(&group);
        status.files += group.len();
        progress(status);
        for (hash, members) in sets {
            let copies = members.into_iter().map(|i| {
                let Candidate { file, stamp } = &group[i];
                let native = paths::native(&file.path);
                let bytes = file.row.file.bytes;
                Copy {
                    path: file.path.clone(),
                    bytes,
                    modified: file.row.file.modified,
                    may_be_cleaned: may_be_cleaned(&file.path),
                    sharing: Volume::holding(&native).sharing(&native, bytes),
                    stamp: *stamp,
                }
            });
            groups.push(Group::new(copies.collect(), group[0].stamp.size as i64, hash, home));
        }
    }
    (report.cloned, report.groups) = groups.into_iter().partition(Group::shares_storage);
    report.groups.sort_by_cached_key(|g| std::cmp::Reverse(g.suggested_saving()));
    Ok(report)
}

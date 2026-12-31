//! Snapper, Timeshift, ZFS, and what Btrfs itself knows. Each tool is asked
//! once. Snapper is told to leave its "used space" out: working that out
//! starts a quota rescan, which reads all of a disk's metadata. The kernel
//! has the same figures in /sys, when quota groups are on.

use serde::Deserialize;

use super::*;
use crate::platform::mountinfo::{Mount, parse_mounts};

const LISTING: Duration = Duration::from_secs(60);
/// Layers of container images are snapshots to Btrfs, but copies of nothing.
const LAYERS: &str = "/btrfs/subvolumes/";
const WRITABLE: &str = "It can be written to, so it may hold work that's nowhere else.";

/// A snapshot as Btrfs lists it, whoever made it.
struct Entry {
    /// From the top of the file system, without a slash before it.
    path: String,
    taken: Option<i64>,
    bytes: Option<i64>,
}

/// A Btrfs file system, however many of its folders are mounted.
struct FileSystem {
    mount: Mount,
    entries: Vec<Entry>,
}

impl Host {
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(format!("{}{path}", self.root)).ok()
    }

    pub(super) fn mounts(&self) -> Vec<Mount> {
        parse_mounts(&self.read("/proc/self/mountinfo").unwrap_or_default())
    }

    /// Without the message bus, as on a rescue system, Snapper has to do the
    /// work itself, which only an administrator's can.
    pub(super) fn needs_no_dbus(&self) -> bool {
        self.is_administrator && !paths::exists(&format!("{}/run/dbus/system_bus_socket", self.root))
    }

    /// Whether it's mounted, or what the computer started from.
    pub(super) fn is_in_use(&self, snapshot: &Snapshot, mounts: &[Mount]) -> bool {
        if let Key::Zfs(name) = &snapshot.key {
            let is_started = || self.started_with(|value| value.ends_with(name.as_str()));
            return mounts.iter().any(|m| m.source == *name) || is_started();
        }
        let Some(folder) = snapshot.folder(mounts) else { return false };
        let is_it = |path: &str| {
            let path = format!("/{}", path.trim_matches('/'));
            path == folder || paths::is_inside(&path, &folder)
        };
        let is_mounted = |m: &Mount| (m.fs_type == "btrfs" && is_it(&m.root)) || snapshot.is_mounted_at(&m.path);
        mounts.iter().any(is_mounted) || self.started_with(is_it)
    }

    /// `rootflags=subvol=@/.snapshots/3/snapshot`, `root=ZFS=pool/root@name`.
    fn started_with(&self, is_it: impl Fn(&str) -> bool) -> bool {
        let line = self.read("/proc/cmdline").unwrap_or_default();
        line.split_whitespace().filter(|w| w.contains('=')).flat_map(|w| w.split(['=', ',']).skip(1)).any(is_it)
    }

    pub(super) fn linux(&self, tools: &[Tool]) -> Survey {
        let mut survey = Survey::default();
        let mounts = self.mounts();
        if tools.contains(&Tool::Snapper) {
            self.snapper(&mut survey);
        }
        if tools.contains(&Tool::Timeshift) {
            self.timeshift(&mut survey);
        }
        if tools.contains(&Tool::ZfsAutoSnapshot) {
            self.zfs(&mut survey);
        }
        if tools.contains(&Tool::Unknown) {
            self.btrfs(&mut survey, &mounts);
        }
        for snapshot in &mut survey.snapshots {
            if self.is_in_use(snapshot, &mounts) {
                snapshot.keep("It's mounted, or the system runs from it.");
            }
        }
        sort_space(&mut survey.space);
        survey
    }

    fn snapper(&self, survey: &mut Survey) {
        let mut configs = paths::names_in(&format!("{}/etc/snapper/configs", self.root));
        if configs.is_empty() || !self.has("snapper") {
            return;
        }
        configs.sort();
        // One this person may not see, or whose drive is unplugged, fails the
        // whole list. Each is asked for by name then.
        let mut answers = vec![(None, self.ask_snapper(None))];
        if configs.len() > 1 && matches!(&answers[0].1, Ok(o) if !o.succeeded()) {
            answers = configs.iter().map(|c| (Some(c.clone()), self.ask_snapper(Some(c)))).collect();
        }
        for (config, answer) in answers {
            let why = match answer {
                Ok(output) if output.succeeded() => {
                    match read_snapper(&output.text(), self.now, |f| self.is_read_only(f)) {
                        Some((snapshots, read)) => {
                            survey.snapshots.extend(snapshots);
                            configs.retain(|c| !read.contains(c));
                            continue;
                        }
                        None => "Its answer couldn't be understood.".to_owned(),
                    }
                }
                Ok(output) => reason(&output),
                Err(error) => error.to_string(),
            };
            let (why, command) = match &config {
                Some(config) => (format!("{config}: {why}"), format!("sudo snapper -c {} list", quoted(config))),
                None => (why, "sudo snapper list --all-configs".into()),
            };
            survey.unread.push(Unread { tool: Tool::Snapper, why, command: Some(command) });
            configs.retain(|c| config.as_ref().is_some_and(|config| c != config));
        }
        // Nobody else is told about the ones they may not see.
        if !configs.is_empty() {
            let why = format!("Only an administrator may see these configurations: {}.", configs.join(", "));
            let command = Some("sudo snapper list --all-configs".to_owned());
            survey.unread.push(Unread { tool: Tool::Snapper, why, command });
        }
    }

    fn ask_snapper(&self, config: Option<&String>) -> Result<command::Output, CommandError> {
        const COLUMNS: &str = "subvolume,number,default,active,type,pre-number,date,cleanup,description,userdata";
        let list = |columns: &str| {
            let mut arguments = vec!["--utc", "--jsonout"];
            if self.needs_no_dbus() {
                arguments.push("--no-dbus");
            }
            match config {
                Some(config) => arguments.extend(["-c", config, "list"]),
                None => arguments.extend(["list", "--all-configs"]),
            }
            arguments.extend(["--disable-used-space", "--columns", columns]);
            self.run("snapper", &arguments, LISTING)
        };
        // Versions before 0.10.5 can't say which ones are read-only: Btrfs
        // is asked about each then.
        match list(&format!("{COLUMNS},read-only")) {
            Ok(o) if !o.succeeded() && o.errors().to_lowercase().contains("column") => list(COLUMNS),
            answer => answer,
        }
    }

    /// None when Btrfs doesn't say, or it's another file system.
    fn is_read_only(&self, folder: &str) -> Option<bool> {
        let output = self.run("btrfs", &["property", "get", "-ts", folder, "ro"], LISTING).ok()?;
        match output.text().trim() {
            "ro=true" => Some(true),
            "ro=false" => Some(false),
            _ => None,
        }
    }

    fn timeshift(&self, survey: &mut Survey) {
        // Never set up, it would pick a disk by itself when asked.
        let is_set_up = || {
            let settings = self.read("/etc/timeshift/timeshift.json").or_else(|| self.read("/etc/timeshift.json"))?;
            let settings: serde_json::Value = serde_json::from_str(&settings).ok()?;
            Some(settings["do_first_run"] != "true" && settings["backup_device_uuid"].as_str() != Some(""))
        };
        if !self.has("timeshift") || is_set_up() == Some(false) {
            return;
        }
        let exists = |path: &str| paths::exists(&format!("{}{path}", self.root));
        if !exists("/etc/timeshift/timeshift.json") && !exists("/etc/timeshift.json") {
            return;
        }
        let mut unread = |why: &str| {
            let command = Some("sudo timeshift --list".to_owned());
            survey.unread.push(Unread { tool: Tool::Timeshift, why: why.to_owned(), command });
        };
        if !self.is_administrator {
            return unread("Timeshift only answers an administrator.");
        }
        match self.run("timeshift", &["--list", "--scripted"], LISTING) {
            Ok(output) => match read_timeshift(&output.text()) {
                Ok(snapshots) => survey.snapshots.extend(snapshots),
                Err(why) => unread(&why.unwrap_or_else(|| reason(&output))),
            },
            Err(error) => unread(&error.to_string()),
        }
    }

    fn zfs(&self, survey: &mut Survey) {
        // Without the kernel's part there are no pools to ask about.
        let is_there = self.read("/proc/filesystems").is_some_and(|f| f.split_whitespace().any(|w| w == "zfs"));
        if !is_there || !self.has("zfs") {
            return;
        }
        let arguments = ["list", "-H", "-p", "-t", "filesystem,volume,snapshot", "-o", ZFS_COLUMNS];
        let answer = self.run("zfs", &arguments, LISTING).map_err(|e| e.to_string());
        let answer = answer.and_then(|o| if o.succeeded() { Ok(o) } else { Err(reason(&o)) });
        match answer.and_then(|o| read_zfs(&o.text()).ok_or("Its answer couldn't be understood.".into())) {
            Ok((snapshots, space)) => {
                survey.snapshots.extend(snapshots);
                survey.space.extend(space);
            }
            Err(why) => {
                let command = Some("sudo zfs list -t snapshot".to_owned());
                survey.unread.push(Unread { tool: Tool::ZfsAutoSnapshot, why, command });
            }
        }
    }

    /// What each snapshot holds alone, and the ones no tool above listed.
    fn btrfs(&self, survey: &mut Survey, mounts: &[Mount]) {
        // The mount closest to the top stands for the whole file system.
        let mut tops: Vec<&Mount> = Vec::new();
        for mount in mounts.iter().filter(|m| m.fs_type == "btrfs") {
            match tops.iter_mut().find(|t| t.source == mount.source) {
                Some(top) if (mount.root.len(), mount.path.len()) < (top.root.len(), top.path.len()) => *top = mount,
                Some(_) => {}
                None => tops.push(mount),
            }
        }
        // Both, as in `scan::used_space`: the home folder can be apart.
        let covered = ["/", self.home.as_str()].map(|p| mount_of(p, mounts).map(|m| &m.source));
        for mount in tops {
            let command = || Some(format!("sudo btrfs subvolume list -s -a {}", quoted(&mount.path)));
            let mut unread = |why: String| {
                survey.unread.push(Unread { tool: Tool::Unknown, why, command: command() });
            };
            if !self.is_administrator {
                unread(format!("Btrfs lists all snapshots on {} only for an administrator.", mount.path));
                continue;
            }
            let sizes = self.quota_groups(&mount.source);
            let answer = self.run("btrfs", &["subvolume", "list", "-s", "-a", &mount.path], LISTING);
            let entries = match answer {
                Ok(output) if output.succeeded() => {
                    read_btrfs(&output.text(), |id| self.exclusive(sizes.as_ref()?, id))
                }
                Ok(output) => {
                    unread(reason(&output));
                    continue;
                }
                Err(error) => {
                    unread(error.to_string());
                    continue;
                }
            };
            let file_system = FileSystem { mount: mount.clone(), entries };
            let is_counted = sizes.is_some();
            let on_startup_disk = covered.contains(&Some(&mount.source));
            file_system.add_to(survey, mounts, is_counted, on_startup_disk);
        }
    }

    /// The folder with a file system's quota groups, if they're on and
    /// their figures are right.
    fn quota_groups(&self, source: &str) -> Option<String> {
        // Through a name like /dev/mapper/root to dm-0.
        let device = paths::name(&paths::canonical(source)).to_owned();
        let top = "/sys/fs/btrfs";
        let has = |id: &String| paths::exists(&format!("{}{top}/{id}/devices/{device}", self.root));
        let id = paths::names_in(&format!("{}{top}", self.root)).into_iter().find(has)?;
        let folder = format!("{top}/{id}/qgroups");
        let is = |file: &str, value: &str| self.read(&format!("{folder}/{file}")).map(|t| t.trim() == value);
        // The simple kind counts for whoever wrote a block first, which says
        // nothing about removing. Before there were two, there's no "mode".
        let is_right = is("enabled", "1")? && is("inconsistent", "0")? && is("mode", "qgroup").unwrap_or(true);
        is_right.then_some(folder)
    }

    fn exclusive(&self, groups: &str, id: u64) -> Option<i64> {
        self.read(&format!("{groups}/0_{id}/exclusive"))?.trim().parse().ok()
    }
}

impl Snapshot {
    /// Its folder from the top of its file system, "/@/.snapshots/3/snapshot".
    fn folder(&self, mounts: &[Mount]) -> Option<String> {
        match &self.key {
            Key::Snapper { .. } => {
                let path = self.snapper_folder()?;
                let mount = mount_of(&path, mounts)?;
                let rest = path.strip_prefix(mount.path.trim_end_matches('/'))?;
                Some(format!("{}{rest}", mount.root.trim_end_matches('/')))
            }
            Key::Timeshift(name) => Some(format!("/timeshift-btrfs/snapshots/{name}")),
            _ => None,
        }
    }

    /// Where Snapper keeps it: LVM's are mounted there.
    fn snapper_folder(&self) -> Option<String> {
        let Key::Snapper { number, .. } = self.key else { return None };
        Some(paths::join(&self.place, &format!(".snapshots/{number}/snapshot")))
    }

    fn is_mounted_at(&self, path: &str) -> bool {
        self.snapper_folder().is_some_and(|f| f == path)
    }
}

impl FileSystem {
    fn add_to(mut self, survey: &mut Survey, mounts: &[Mount], is_counted: bool, on_startup_disk: bool) {
        // After going back to a snapshot, the system itself is one to Btrfs.
        let is_live = |e: &Entry| mounts.iter().any(|m| m.fs_type == "btrfs" && m.root.trim_matches('/') == e.path);
        self.entries.retain(|e| !format!("/{}", e.path).contains(LAYERS) && !is_live(e));
        if self.entries.is_empty() {
            return;
        }
        let total = self.entries.iter().map(|e| e.bytes.unwrap_or(0)).sum();
        for snapshot in &mut survey.snapshots {
            let Some(folder) = snapshot.folder(mounts) else { continue };
            // Timeshift's has one for each part of the system.
            let is_part = |e: &Entry| {
                let path = format!("/{}", e.path);
                path == folder || paths::is_inside(&path, &folder)
            };
            let (parts, others): (Vec<Entry>, Vec<Entry>) = self.entries.into_iter().partition(is_part);
            self.entries = others;
            if !parts.is_empty() && is_counted {
                snapshot.bytes = parts.iter().map(|e| e.bytes).sum();
            }
        }
        for entry in self.entries {
            let id = format!("btrfs:{}:/{}", self.mount.path, entry.path);
            let mut snapshot =
                Snapshot::new(id, Tool::Unknown, &self.mount.path, &entry.path, entry.taken, Key::Unknown);
            snapshot.bytes = entry.bytes;
            survey.snapshots.push(snapshot);
        }
        let note = if is_counted {
            "What snapshots share only with each other isn't counted."
        } else {
            "Btrfs only knows while its quota groups are on. Ballast leaves them off: they slow the disk down."
        };
        survey.space.push(Space {
            place: self.mount.path,
            bytes: is_counted.then_some(total),
            at_least: true,
            limit: None,
            note: Some(note.into()),
            on_startup_disk,
        });
    }
}

fn quoted(path: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-@+".contains(c);
    if path.chars().all(is_plain) { path.to_owned() } else { format!("'{}'", path.replace('\'', r"'\''")) }
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct SnapperRow {
    subvolume: String,
    number: u64,
    // Missing where there's no such thing, as on LVM.
    #[serde(default)]
    default: bool,
    #[serde(default)]
    active: bool,
    r#type: String,
    pre_number: Option<u64>,
    date: String,
    #[serde(default)]
    cleanup: String,
    #[serde(default)]
    description: String,
    userdata: Option<BTreeMap<String, String>>,
    read_only: Option<bool>,
}

/// The snapshots, and the names of the configurations they're from. Only
/// where Snapper doesn't say it, `is_read_only` is asked about a folder.
pub(super) fn read_snapper(
    text: &str,
    now: i64,
    is_read_only: impl Fn(&str) -> Option<bool>,
) -> Option<(Vec<Snapshot>, Vec<String>)> {
    let configs: BTreeMap<String, Vec<SnapperRow>> = serde_json::from_str(text).ok()?;
    let mut snapshots = Vec::new();
    for (config, rows) in &configs {
        let id = |number: u64| format!("snapper:{config}:{number}");
        // Number 0 is the folder as it is now.
        for row in rows.iter().filter(|r| r.number != 0) {
            let taken = dates::from_iso(&format!("{}Z", row.date.trim().replace(' ', "T")));
            let key = Key::Snapper { config: config.clone(), number: row.number };
            let name = row.number.to_string();
            let mut snapshot = Snapshot::new(id(row.number), Tool::Snapper, &row.subvolume, &name, taken, key);
            let half = match row.r#type.as_str() {
                "pre" => rows.iter().find(|r| r.r#type == "post" && r.pre_number == Some(row.number)),
                "post" => rows.iter().find(|r| Some(r.number) == row.pre_number),
                _ => None,
            };
            snapshot.pair = half.map(|h| id(h.number));
            let when = match row.r#type.as_str() {
                "pre" => "before a change",
                "post" => "after a change",
                _ if row.cleanup.is_empty() => "Snapper never removes it by itself",
                _ => "",
            };
            snapshot.note = [row.description.as_str(), when]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
            let marks = row.userdata.iter().flatten();
            if row.active {
                snapshot.keep("The system is running from it.");
            } else if row.default {
                snapshot.keep("The computer starts from it next time.");
            } else if marks.into_iter().any(|(k, v)| k == "important" && v != "no") {
                snapshot.keep("It's marked important.");
            } else if row.read_only == Some(false) || row.description.starts_with("writable copy of") {
                snapshot.keep(WRITABLE);
            } else if row.r#type == "pre" && half.is_none() && taken.is_none_or(|t| now - t < RECENT) {
                snapshot.keep("The change it was made for may still be going on.");
            } else if row.read_only.is_none() {
                match snapshot.snapper_folder().and_then(|f| is_read_only(&f)) {
                    Some(true) => {}
                    Some(false) => snapshot.keep(WRITABLE),
                    None => snapshot.keep("Nobody can tell whether it can be written to."),
                }
            }
            snapshots.push(snapshot);
        }
    }
    Some((snapshots, configs.into_keys().collect()))
}

/// Its table, or why there is none; `Err(None)` when it doesn't say.
pub(super) fn read_timeshift(text: &str) -> std::result::Result<Vec<Snapshot>, Option<String>> {
    let field = |name: &str| {
        text.lines().find_map(|l| l.split_once(" : ").filter(|(n, _)| n.trim() == name)).map(|(_, v)| v.trim())
    };
    let device = field("Device").filter(|d| *d != "Not Selected");
    let Some(device) = device else {
        let is_answer = text.contains("Not Selected");
        return Err(is_answer.then(|| "The disk it keeps its snapshots on isn't connected.".into()));
    };
    let mut lines = text.lines().skip_while(|l| !(l.starts_with("Num") && l.contains("Description")));
    let Some(header) = lines.next() else {
        return if text.contains("No snapshots") { Ok(Vec::new()) } else { Err(None) };
    };
    // Columns are as wide as their widest text.
    let columns = header.find("Tags").zip(header.find("Description"));
    let Some((tags_at, note_at)) = columns else { return Err(None) };
    let mut snapshots = Vec::new();
    for line in lines.skip(1).take_while(|l| !l.trim().is_empty()) {
        let mut words = line.split_whitespace();
        let (Some(_), Some(">"), Some(name)) = (words.next(), words.next(), words.next()) else { return Err(None) };
        let taken = name
            .split_once('_')
            .and_then(|(day, time)| dates::from_iso(&format!("{day}T{}Z", time.replace('-', ":"))).map(from_local));
        let key = Key::Timeshift(name.to_owned());
        let mut snapshot = Snapshot::new(format!("timeshift:{name}"), Tool::Timeshift, device, name, taken, key);
        let tags = line.get(tags_at..note_at).unwrap_or("").split_whitespace().filter_map(|tag| {
            Some(match tag {
                "O" => "made by hand",
                "B" => "at startup",
                "H" => "hourly",
                "D" => "daily",
                "W" => "weekly",
                "M" => "monthly",
                _ => return None,
            })
        });
        let note = line.get(note_at..).unwrap_or("").trim();
        snapshot.note = Some(note).filter(|n| !n.is_empty()).into_iter().chain(tags).collect::<Vec<_>>().join(", ");
        // What it can't name it can't be asked to remove either.
        if taken.is_none() {
            snapshot.keep("Its name isn't one of Timeshift's.");
        }
        snapshots.push(snapshot);
    }
    Ok(snapshots)
}

/// The first thing it says it failed to do. Other lines starting with "E:"
/// are about folders it looks into in passing.
pub(super) fn timeshift_problem(text: &str) -> Option<&str> {
    text.lines().filter_map(|l| l.trim().strip_prefix("E: ")).find(|l| l.starts_with("Failed to"))
}

const ZFS_COLUMNS: &str = "name,type,creation,used,usedbysnapshots,userrefs,clones";

pub(super) fn read_zfs(text: &str) -> Option<(Vec<Snapshot>, Vec<Space>)> {
    let (mut snapshots, mut space) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let [name, kind, creation, used, by_snapshots, holds, clones] = line.split('\t').collect::<Vec<_>>()[..] else {
            return None;
        };
        if kind != "snapshot" {
            let bytes = by_snapshots.parse().ok().filter(|b| *b > 0);
            space.extend(bytes.map(|bytes| Space {
                place: name.to_owned(),
                bytes: Some(bytes),
                at_least: false,
                limit: None,
                note: None,
                // ZFS leaves them out of what it says a disk has.
                on_startup_disk: false,
            }));
            continue;
        }
        let (dataset, short) = name.split_once('@')?;
        let label = automatic(short);
        let tool = if label.is_some() { Tool::ZfsAutoSnapshot } else { Tool::Unknown };
        let taken = creation.parse().ok();
        let key = if label.is_some() { Key::Zfs(name.to_owned()) } else { Key::Unknown };
        let mut snapshot = Snapshot::new(format!("zfs:{name}"), tool, dataset, short, taken, key);
        snapshot.bytes = used.parse().ok();
        snapshot.note = label.unwrap_or_default().to_owned();
        if holds != "0" {
            snapshot.keep("Something holds on to it, such as a backup that needs it.");
        } else if !matches!(clones, "-" | "") {
            snapshot.keep(format!("{clones} is made from it."));
        }
        snapshots.push(snapshot);
    }
    Some((snapshots, space))
}

/// The "hourly" of "zfs-auto-snap_hourly-2026-12-31-1917". Nothing else is
/// taken for its own: "%" and "," mean several snapshots to `zfs destroy`.
pub(super) fn automatic(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("zfs-auto-snap_")?;
    let (label, date) = rest.split_at_checked(rest.len().checked_sub(16)?)?;
    let is_date = date.bytes().enumerate().all(|(i, b)| match i {
        0 | 5 | 8 | 11 => b == b'-',
        _ => b.is_ascii_digit(),
    });
    let is_word = !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b));
    (is_date && is_word).then_some(label)
}

/// `btrfs subvolume list -s -a`: "ID 258 gen 7 cgen 7 top level 257 otime
/// 2026-12-31 19:01:32 path <FS_TREE>/@/.snapshots/1/snapshot".
fn read_btrfs(text: &str, bytes: impl Fn(u64) -> Option<i64>) -> Vec<Entry> {
    let read = |line: &str| {
        let (facts, path) = line.split_once(" path ")?;
        let mut words = facts.split_whitespace();
        let id = words.nth(1)?.parse().ok()?;
        let taken = facts
            .split_once(" otime ")
            .and_then(|(_, date)| dates::from_iso(&format!("{}Z", date.trim().replace(' ', "T"))).map(from_local));
        let path = path.strip_prefix("<FS_TREE>/").unwrap_or(path).to_owned();
        Some(Entry { path, taken, bytes: bytes(id) })
    };
    text.lines().filter_map(read).collect()
}

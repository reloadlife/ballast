//! What AI coding agents leave behind (Claude, T3 Code, Codex, Cursor,
//! Gemini, Grok, Cloud Code), and their local virtual machines: caches,
//! runaway task logs, superseded databases, old versions, transcripts and
//! rollback copies.

use super::{Context, file, found};
use crate::catalog::Category::{self, Caches, Developer};
use crate::catalog::CleanAction::{Contents, Remove};
use crate::catalog::{CleanAction, Found};
use crate::paths::{self, join};
use crate::safety::newer_version;
use crate::system::System;

pub(super) struct Floors {
    /// Caches and folders.
    pub general: i64,
    /// One project's transcripts, one conversation's logs.
    pub session: i64,
    /// Old versions and `.old` programs.
    pub binary: i64,
}

pub(super) fn source(context: &Context) -> Vec<Found> {
    find(context, &Floors { general: 50 << 20, session: 100 << 20, binary: 20 << 20 })
}

pub(super) fn find(context: &Context, floors: &Floors) -> Vec<Found> {
    let mut list = List { context, floors, all: Vec::new() };
    let support = match context.system {
        System::Mac => "Library/Application Support",
        System::Linux => ".config",
        System::Windows => "AppData/Roaming",
    };
    let at = |path: &str| format!("{support}/{path}");

    let cache = if context.system == System::Mac { "Claude/Cache.noindex" } else { "Claude/Cache" };
    list.folder("Claude Desktop cache", &at(cache), Caches, Remove);
    let mut roots = vec![at("Claude")];
    if context.system == System::Windows {
        // Installed from a package, Windows keeps its data apart.
        let packages = "AppData/Local/Packages";
        let names = sorted(&context.at(packages)).into_iter().filter(|n| n.starts_with("Claude_"));
        roots.extend(names.map(|name| format!("{packages}/{name}/LocalCache/Roaming/Claude")));
    }
    for root in &roots {
        list.folder("Claude Linux VM image", &format!("{root}/vm_bundles"), Developer, Remove);
        list.folder("Claude scratch workspaces", &format!("{root}/scratch-workspaces"), Developer, Remove);
        list.folder("Claude Desktop Code sessions", &format!("{root}/claude-code-sessions"), Developer, Remove);
        list.folder("Claude Code runtime copies", &format!("{root}/claude-code-fixed"), Developer, Remove);
    }
    list.partitions(&at("Claude/Partitions"), "Claude");
    list.projects(".claude/projects", "Claude Code transcripts");

    list.folder("T3 Code caches", ".t3/caches", Caches, Contents);
    list.folder("T3 Code logs", ".t3/userdata/logs", Caches, Contents);
    list.folder("T3 Code web cache", &at("t3code-v2/Cache"), Caches, Remove);
    list.folder("T3 Code script cache", &at("t3code-v2/Code Cache"), Caches, Remove);
    list.partitions(&at("t3code-v2/Partitions"), "T3 Code");
    list.each(".t3/recovery", floors.general, |name| format!("T3 Code recovery snapshot ({name})"));
    // The first version's database, once the second has its own.
    if paths::exists(&context.at(".t3/userdata/statev2.sqlite")) {
        list.file("T3 Code legacy v1 database", ".t3/userdata/state.sqlite", Developer, floors.general);
    }
    let accounts = ".t3/userdata/providers/antigravity";
    for account in context.reader.subfolders(&context.at(accounts)) {
        list.conversations(&format!("{accounts}/{}/antigravity-acp/brain", account.name), "T3 Code agent logs");
    }

    list.folder("Codex archived sessions", ".codex/archived_sessions", Developer, Remove);
    list.folder("Codex session transcripts", ".codex/sessions", Developer, Remove);
    list.folder("Codex downloaded packages", ".codex/packages", Developer, Remove);
    list.folder("Cursor plugin cache", ".cursor/plugins/cache", Caches, Remove);
    list.projects(".cursor/projects", "Cursor agent history");
    list.conversations(".gemini/antigravity-cli/brain", "Antigravity CLI logs");
    list.folder("Grok CLI downloads", ".grok/downloads", Caches, Remove);
    list.folder("Grok marketplace cache", ".grok/marketplace-cache", Caches, Remove);
    list.folder("Grok daemon sessions", ".grok/agent-host-daemon/sessions", Developer, Remove);
    list.folder("Grok sessions", ".grok/sessions", Developer, Remove);
    list.folder("Cloud Code LSP logs", &at("cloud-code/duet-ai-lsp/logs"), Caches, Remove);

    list.older_versions(".local/share/claude/versions", "Old Claude Code binary");
    let cursor = if context.system == System::Windows { "AppData/Local" } else { ".local/share" };
    list.older_versions(&format!("{cursor}/cursor-agent/versions"), "Old Cursor Agent binary");
    list.older_versions(&at("cloud-code/bin/versions"), "Old Cloud Code binary");
    for name in sorted(&context.at(".local/bin")).iter().filter(|n| n.ends_with(".old")) {
        list.file(&format!("Old CLI binary: {name}"), &format!(".local/bin/{name}"), Caches, floors.binary);
    }

    if context.system == System::Mac {
        list.folder("AgentHarness cache", &at("AgentHarness/cache"), Caches, Remove);
        let machines = at("AgentHarness/vm");
        for name in sorted(&context.at(&machines)) {
            let what = if name.contains("-before-update") {
                "pre-update VM backup"
            } else if name.ends_with(".plugin-install") {
                "staging VM image"
            } else {
                continue;
            };
            let path = format!("{machines}/{name}");
            list.file(&format!("AgentHarness {what} ({name})"), &path, Developer, floors.general);
        }
    }
    list.all
}

fn sorted(folder: &str) -> Vec<String> {
    let mut names = paths::names_in(folder);
    names.sort();
    names
}

/// Rows found so far. Paths are given from the home folder.
struct List<'a> {
    context: &'a Context<'a>,
    floors: &'a Floors,
    all: Vec<Found>,
}

impl List<'_> {
    fn folder(&mut self, name: &str, path: &str, category: Category, action: CleanAction) {
        self.all.extend(self.context.folder(name, self.context.at(path), category, action, self.floors.general));
    }

    fn file(&mut self, name: &str, path: &str, category: Category, floor: i64) {
        self.all.extend(file(name, self.context.at(path), category, Remove, floor));
    }

    /// One row for each folder in `path`.
    fn each(&mut self, path: &str, floor: i64, name: impl Fn(&str) -> String) {
        let folder = self.context.at(path);
        for row in self.context.reader.subfolders(&folder).iter().filter(|r| r.total >= floor) {
            self.all.push(found(name(&row.name), join(&folder, &row.name), Developer, Remove, row));
        }
    }

    fn projects(&mut self, path: &str, what: &str) {
        self.each(path, self.floors.session, |name| format!("{what} ({})", readable_project(name)));
    }

    /// The task and step logs of each conversation, which nothing trims.
    fn conversations(&mut self, path: &str, what: &str) {
        let (root, floor) = (self.context.at(path), self.floors.session);
        for row in self.context.reader.subfolders(&root).iter().filter(|r| r.total >= floor) {
            let id: String = row.name.chars().take(8).collect();
            let logs = join(&join(&root, &row.name), ".system_generated");
            self.all.extend(self.context.folder(format!("{what} ({id})"), logs, Developer, Remove, floor));
        }
    }

    /// The caches of an Electron app's embedded browsers.
    fn partitions(&mut self, path: &str, app: &str) {
        const CACHES: [&str; 6] = [
            "Cache",
            "Cache.noindex",
            "Code Cache",
            "GPUCache",
            "Service Worker/CacheStorage",
            "Shared Dictionary/cache",
        ];
        let (root, floor) = (self.context.at(path), self.floors.general);
        for row in self.context.reader.subfolders(&root).iter().filter(|r| r.total >= floor) {
            for cache in CACHES {
                let name = format!("{app} preview {}", cache.to_lowercase());
                let path = join(&join(&root, &row.name), cache);
                self.all.extend(self.context.folder(name, path, Caches, Remove, floor));
            }
        }
    }

    /// Versions with a newer one beside them. Some are folders, some files.
    fn older_versions(&mut self, path: &str, label: &str) {
        let folder = self.context.at(path);
        let names = sorted(&folder);
        for name in names.iter().filter(|n| newer_version(n, &names).is_some()) {
            let (title, path) = (format!("{label} ({name})"), join(&folder, name));
            let row = self.context.folder(title.as_str(), path.clone(), Caches, Remove, self.floors.binary);
            self.all.extend(row.or_else(|| file(title, path, Caches, Remove, self.floors.binary)));
        }
    }
}

/// "-Users-me-projects-me-pixevel-com" → "pixevel-com".
pub(super) fn readable_project(name: &str) -> String {
    let parts: Vec<&str> = name.split('-').filter(|p| !p.is_empty()).collect();
    let tail = match parts.iter().rposition(|p| matches!(*p, "projects" | "repos" | "src")) {
        // The folder after it is usually the owner.
        Some(at) if at + 2 < parts.len() => &parts[at + 2..],
        Some(at) if at + 1 < parts.len() => &parts[at + 1..],
        _ => &parts[parts.len().saturating_sub(2)..],
    };
    tail.join("-")
}

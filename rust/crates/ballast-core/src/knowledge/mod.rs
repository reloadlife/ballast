//! What Ballast knows about locations on disk: what each is, who uses it,
//! whether it can go, and how it comes back. The safety rules ask here
//! before their general rules, and "What is this?" is answered from here.
//!
//! `macos.json` is generated from the Swift tables; `KnowledgeTableTests`
//! in the app's tests fails when the two differ.

mod linux;
#[cfg(test)]
mod tests;
mod windows;

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::catalog::CleanAction;
use crate::paths;
use crate::safety::Level;
use crate::system::{System, glob};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Cache,
    Download,
    UserData,
    Model,
    Backup,
    Log,
    BuildOutput,
    Installer,
    AppSupport,
    System,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Cache => "Cache",
            Self::Download => "Downloads",
            Self::UserData => "Your data",
            Self::Model => "AI model",
            Self::Backup => "Backup",
            Self::Log => "Logs",
            Self::BuildOutput => "Build output",
            Self::Installer => "Installer",
            Self::AppSupport => "App data",
            Self::System => "System data",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", from = "Raw")]
pub struct Entry {
    /// Stable identifier, "domain.thing": never shown, safe to persist.
    pub id: String,
    /// What it is, in a few words: "Apple Music downloads".
    pub name: String,
    /// Relative to the home folder, or absolute. `*`, `?` and `[…]` match
    /// within one component; anything inside a match is covered too.
    pub path: String,
    /// Apps that use it, by identifier or name: one of them running means
    /// "quit first". Empty for generic patterns, where the folder names the
    /// wildcards matched stand in.
    pub owners: Vec<String>,
    pub kind: Kind,
    pub verdict: Level,
    /// The verdict for things inside it, when it differs: a backup can go
    /// as a whole, but removing files out of it corrupts it.
    pub inside: Option<Level>,
    /// How Ballast would free it, when it can.
    pub action: Option<CleanAction>,
    /// What happens when it's removed, and how it comes back.
    pub regenerates: String,
    /// The in-app way to clean it, when there is one.
    pub guidance: Option<String>,
    /// macOS only shows it to apps with Full Disk Access.
    pub full_disk_access: bool,
    /// Synced or system-managed: nothing inside may be overridden by a more
    /// specific entry, and it is never cleaned.
    pub never_touch: bool,
    /// Versioned siblings: a folder for an older version than one beside it
    /// is left over, so safe.
    pub older_versions_safe: bool,
    /// A regenerable cache inside a library package, which may be cleaned
    /// when the app is quit.
    pub inside_library: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Raw {
    id: String,
    name: String,
    path: String,
    #[serde(default)]
    owners: Vec<String>,
    kind: Kind,
    verdict: Level,
    inside: Option<Level>,
    action: Option<String>,
    command: Option<String>,
    regenerates: String,
    guidance: Option<String>,
    #[serde(default)]
    full_disk_access: bool,
    #[serde(default)]
    never_touch: bool,
    #[serde(default)]
    older_versions_safe: bool,
    #[serde(default)]
    inside_library: bool,
}

impl From<Raw> for Entry {
    fn from(raw: Raw) -> Self {
        let action = match (raw.action.as_deref(), raw.command) {
            (Some("remove"), _) => Some(CleanAction::Remove),
            (Some("contents"), _) => Some(CleanAction::Contents),
            (Some("emptyTrash"), _) => Some(CleanAction::EmptyTrash),
            (Some("command"), Some(command)) => Some(CleanAction::Command(command)),
            _ => None,
        };
        Self {
            id: raw.id,
            name: raw.name,
            path: raw.path,
            owners: raw.owners,
            kind: raw.kind,
            verdict: raw.verdict,
            inside: raw.inside,
            action,
            regenerates: raw.regenerates,
            guidance: raw.guidance,
            full_disk_access: raw.full_disk_access,
            never_touch: raw.never_touch,
            older_versions_safe: raw.older_versions_safe,
            inside_library: raw.inside_library,
        }
    }
}

impl Entry {
    fn guided(&self, text: String) -> String {
        match &self.guidance {
            Some(guidance) => format!("{text} {guidance}"),
            None => text,
        }
    }

    /// The verdict's reason, in the words shown in the Cleanup List.
    pub fn reason(&self) -> String {
        self.guided(format!("{}. {}", self.name, self.regenerates))
    }

    pub fn is_literal(&self) -> bool {
        !self.path.contains(['*', '?', '['])
    }

    pub fn is_absolute(&self) -> bool {
        self.path.starts_with('/') || self.path.as_bytes().get(1) == Some(&b':')
    }
}

/// An entry matched against a path.
#[derive(Debug, Clone, PartialEq)]
pub struct Match<'a> {
    pub entry: &'a Entry,
    /// The folder the pattern matched: the path itself or one of its parents.
    pub path: String,
    /// The path is inside `path` rather than the folder itself.
    pub is_inside: bool,
    /// What each wildcard component matched, in order.
    pub captures: Vec<String>,
}

impl Match<'_> {
    pub fn level(&self) -> Level {
        self.entry.inside.filter(|_| self.is_inside).unwrap_or(self.entry.verdict)
    }

    pub fn reason(&self) -> String {
        let entry = self.entry;
        if !self.is_inside {
            return entry.reason();
        }
        if self.level() == Level::Blocked && entry.verdict != Level::Blocked {
            return entry.guided(format!("Inside: {}. Removing pieces of it can damage the rest.", entry.name));
        }
        entry.guided(format!("Inside: {}. {}", entry.name, entry.regenerates))
    }

    /// Who to look for among running apps: the entry's owners, or for a
    /// generic pattern the folder names it matched ("Slack" in
    /// Application Support/*/Cache) and the one below.
    pub fn owner_keys(&self, path: &str) -> Vec<String> {
        if !self.entry.owners.is_empty() {
            return self.entry.owners.clone();
        }
        let mut keys = self.captures.clone();
        let below = path.get(self.path.len()..).unwrap_or("").split('/').find(|p| !p.is_empty());
        if self.is_inside {
            keys.extend(below.map(str::to_owned));
        }
        keys
    }

    /// How Ballast would free this exact path, when it can. An entry's
    /// action is for the folder it describes, not for a piece of it.
    pub fn action(&self) -> Option<&CleanAction> {
        self.entry.action.as_ref().filter(|_| !self.is_inside && self.level() != Level::Blocked)
    }
}

struct Compiled {
    entry: Entry,
    components: Vec<String>,
    literal: Vec<bool>,
}

impl Compiled {
    fn rank(&self) -> (bool, usize, usize) {
        (self.entry.never_touch, self.literal.iter().filter(|l| **l).count(), self.components.len())
    }
}

/// One system's tables.
pub struct Knowledge {
    system: System,
    compiled: Vec<Compiled>,
    by_id: HashMap<String, usize>,
}

static MAC: LazyLock<Knowledge> = LazyLock::new(|| {
    let mut entries: Vec<Entry> = serde_json::from_str(include_str!("macos.json")).expect("macos.json is checked");
    for entry in &mut entries {
        if let Some(rest) = entry.path.strip_prefix("$TMPDIR") {
            // Under $TMPDIR, which is different for every account.
            let folder = paths::canonical(&crate::temporary::user_directory());
            entry.path = match folder.strip_prefix(&format!("{}/", paths::home())) {
                Some(relative) => format!("{relative}{rest}"),
                None => format!("{folder}{rest}"),
            };
        }
    }
    Knowledge::new(System::Mac, entries)
});
static LINUX: LazyLock<Knowledge> = LazyLock::new(|| Knowledge::new(System::Linux, linux::entries()));
static WINDOWS: LazyLock<Knowledge> = LazyLock::new(|| Knowledge::new(System::Windows, windows::entries()));

impl Knowledge {
    fn new(system: System, entries: Vec<Entry>) -> Self {
        let compiled: Vec<Compiled> = entries
            .into_iter()
            .map(|entry| {
                let components: Vec<String> = entry
                    .path
                    .split('/')
                    .filter(|c| !c.is_empty())
                    .map(|c| if system.ignores_case() { c.to_lowercase() } else { c.to_owned() })
                    .collect();
                let literal = components.iter().map(|c| !c.contains(['*', '?', '['])).collect();
                Compiled { entry, components, literal }
            })
            .collect();
        let by_id = compiled.iter().enumerate().rev().map(|(i, c)| (c.entry.id.clone(), i)).collect();
        Self { system, compiled, by_id }
    }

    pub fn of(system: System) -> &'static Self {
        match system {
            System::Mac => &MAC,
            System::Linux => &LINUX,
            System::Windows => &WINDOWS,
        }
    }

    pub fn current() -> &'static Self {
        Self::of(System::CURRENT)
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.compiled.iter().map(|c| &c.entry)
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.by_id.get(id).map(|i| &self.compiled[*i].entry)
    }

    /// The entry that describes `path` (a display path), if any. The most
    /// specific pattern wins: the most literal components, then the most
    /// components, then the earlier entry. One marked `never_touch` beats
    /// anything more specific inside it.
    pub fn lookup(&self, path: &str, home: &str) -> Option<Match<'_>> {
        let path = if self.system == System::Mac { paths::unaliased(path) } else { path.into() };
        let in_home =
            |start: &str| if self.system.ignores_case() { start.eq_ignore_ascii_case(home) } else { start == home };
        let relative =
            path.split_at_checked(home.len()).filter(|(start, rest)| in_home(start) && rest.starts_with('/'));
        let relative = relative.map(|(_, rest)| rest);
        let absolute = relative.is_none();
        let parts: Vec<&str> = relative.unwrap_or(&path).split('/').filter(|p| !p.is_empty()).collect();
        if absolute && !path.starts_with('/') && path.as_bytes().get(1) != Some(&b':') {
            return None;
        }
        let ignore_case = self.system.ignores_case();
        let folded: Vec<String> =
            parts.iter().map(|p| if ignore_case { p.to_lowercase() } else { (*p).to_owned() }).collect();

        let mut best: Option<(&Compiled, Vec<String>)> = None;
        for candidate in &self.compiled {
            if candidate.entry.is_absolute() != absolute || candidate.components.len() > parts.len() {
                continue;
            }
            let mut captures = Vec::new();
            let matches = candidate.components.iter().enumerate().all(|(i, component)| {
                if candidate.literal[i] {
                    return *component == folded[i];
                }
                let matches = glob(component, parts[i], ignore_case);
                if matches {
                    captures.push(parts[i].to_owned());
                }
                matches
            });
            if matches && best.as_ref().is_none_or(|(current, _)| candidate.rank() > current.rank()) {
                best = Some((candidate, captures));
            }
        }
        let (found, captures) = best?;
        let count = found.components.len();
        let base = if !absolute {
            format!("{home}/")
        } else if path.starts_with('/') {
            "/".into()
        } else {
            String::new()
        };
        let matched = base + &parts[..count].join("/");
        Some(Match { entry: &found.entry, path: matched, is_inside: parts.len() > count, captures })
    }

    /// Entries without wildcards, as absolute paths: what can be listed or
    /// kept by exact path.
    pub fn literal_paths(&self, home: &str, include: impl Fn(&Entry) -> bool) -> Vec<String> {
        self.entries()
            .filter(|e| e.is_literal() && include(e))
            .map(|e| if e.is_absolute() { e.path.clone() } else { paths::join(home, &e.path) })
            .collect()
    }
}

// MARK: Building blocks for the Linux and Windows tables

const CURSOR_AGENT: &str =
    "A downloaded Cursor Agent program. Older versions beside the newest one are left over after upgrades.";

fn entry(id: &str, name: &str, path: &str, kind: Kind, verdict: Level, regenerates: &str) -> Entry {
    Entry {
        id: id.into(),
        name: name.into(),
        path: path.into(),
        owners: Vec::new(),
        kind,
        verdict,
        inside: None,
        action: None,
        regenerates: regenerates.into(),
        guidance: None,
        full_disk_access: false,
        never_touch: false,
        older_versions_safe: false,
        inside_library: false,
    }
}

/// Fetched or made again when needed.
fn cache(id: &str, name: &str, path: &str, regenerates: &str) -> Entry {
    entry(id, name, path, Kind::Cache, Level::Safe, regenerates).action(CleanAction::Remove)
}

/// Can go, but only someone who knows what it holds can say so.
fn review(id: &str, name: &str, path: &str, kind: Kind, regenerates: &str) -> Entry {
    entry(id, name, path, kind, Level::Caution, regenerates).action(CleanAction::Remove)
}

fn protected(id: &str, name: &str, path: &str, kind: Kind, regenerates: &str) -> Entry {
    entry(id, name, path, kind, Level::Blocked, regenerates)
}

/// A program that keeps every version it downloaded: only older ones can go.
fn older_versions(id: &str, name: &str, path: &str, regenerates: &str) -> Entry {
    Entry { older_versions_safe: true, ..protected(id, name, path, Kind::Download, regenerates) }
}

/// What Claude's desktop app keeps for its tasks below `root`. Only the
/// virtual machine goes as a whole or not at all.
fn claude_tasks(suffix: &str, root: &str, owners: &[&str]) -> Vec<Entry> {
    let look = |id: &str, name: &str, folder: &str, kind: Kind, regenerates: &str| {
        review(&format!("{id}{suffix}"), name, &format!("{root}/{folder}"), kind, regenerates).owners(owners)
    };
    vec![
        look(
            "claude.vm-bundles",
            "Claude's Linux VM image",
            "vm_bundles",
            Kind::Download,
            "The Linux virtual machine Claude downloads to run tasks. Claude downloads it again the next time a task needs it.",
        )
        .inside(Level::Blocked),
        look(
            "claude.scratch-workspaces",
            "Claude scratch workspaces",
            "scratch-workspaces",
            Kind::Cache,
            "Temporary workspaces Claude Desktop created for tasks. Active sessions may still reference them.",
        ),
        look(
            "claude.code-sessions",
            "Claude Desktop Code sessions",
            "claude-code-sessions",
            Kind::Cache,
            "Session state Claude Desktop kept for Claude Code runs. Removing it clears past session previews.",
        ),
        look(
            "claude.code-fixed",
            "Claude Code runtime copies",
            "claude-code-fixed",
            Kind::Download,
            "Pinned Claude Code programs Claude Desktop downloaded. Claude downloads them again if needed.",
        ),
    ]
}

/// Files that may not have reached the server yet.
fn synced(id: &str, name: &str, path: &str, regenerates: &str) -> Entry {
    Entry { never_touch: true, ..protected(id, name, path, Kind::System, regenerates) }
}

impl Entry {
    fn owners(mut self, owners: &[&str]) -> Self {
        self.owners = owners.iter().map(|o| (*o).to_owned()).collect();
        self
    }
    fn action(mut self, action: CleanAction) -> Self {
        self.action = Some(action);
        self
    }
    fn command(self, command: &str) -> Self {
        self.action(CleanAction::Command(command.into()))
    }
    fn guidance(mut self, text: &str) -> Self {
        self.guidance = Some(text.into());
        self
    }
    fn quit_first(mut self) -> Self {
        self.verdict = Level::QuitFirst;
        self
    }
    fn inside(mut self, level: Level) -> Self {
        self.inside = Some(level);
        self
    }
}

/// The cache folders Chromium and Electron keep inside a profile.
pub const CHROMIUM_PROFILE_CACHES: [(&str, &str); 10] = [
    ("Cache", "web cache"),
    ("Code Cache", "compiled script cache"),
    ("GPUCache", "graphics cache"),
    ("DawnCache", "graphics shader cache"),
    ("DawnGraphiteCache", "graphics shader cache"),
    ("DawnWebGPUCache", "WebGPU shader cache"),
    ("Service Worker/CacheStorage", "offline website copies"),
    ("Service Worker/ScriptCache", "website script cache"),
    ("Shared Dictionary/cache", "shared compression dictionary cache"),
    ("Crashpad", "crash reports waiting to be sent"),
];

/// Kept once per install, beside the profiles.
const CHROMIUM_SHARED_CACHES: [(&str, &str); 6] = [
    ("GrShaderCache", "graphics shader cache"),
    ("ShaderCache", "graphics shader cache"),
    ("GraphiteDawnCache", "graphics shader cache"),
    ("component_crx_cache", "downloaded browser components"),
    ("extensions_crx_cache", "downloaded extension packages"),
    ("Crashpad", "crash reports waiting to be sent"),
];

/// "Service Worker/CacheStorage" → "service-worker-cachestorage".
fn slug(text: &str) -> String {
    text.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect()
}

/// An Electron app's data: protected as a whole, with its regenerable
/// caches carved out.
fn electron(id: &str, app: &str, root: &str, owners: &[&str]) -> Vec<Entry> {
    let mut found =
        vec![
        protected(id, &format!("{app}'s data"), root, Kind::AppSupport, &format!(
            "Your sign-in, settings and anything {app} saved locally. Removing it signs you out and can lose data."
        ))
        .owners(owners),
    ];
    let more = [
        ("logs", "logs"),
        ("CachedData", "compiled code cache"),
        ("CachedExtensionVSIXs", "downloaded extension packages"),
    ];
    for (folder, name) in CHROMIUM_PROFILE_CACHES.iter().chain(&more) {
        for (suffix, middle) in [("", ""), (".partition", "Partitions/*/")] {
            let id = format!("{id}{suffix}.{}", slug(folder));
            let path = format!("{root}/{middle}{folder}");
            let again = format!("{app} makes it again as you use it.");
            found.push(cache(&id, &format!("{app} {name}"), &path, &again).owners(owners).quit_first());
        }
    }
    found
}

/// A Chromium browser: profiles protected, caches carved out.
fn chromium(id: &str, browser: &str, root: &str, web_cache: Option<&str>, owners: &[&str]) -> Vec<Entry> {
    let again = format!("{browser} fills it again as you browse; pages load a little slower at first.");
    let quit = |entry: Entry| entry.owners(owners).quit_first();
    let mut found = vec![
        protected(id, &format!("{browser} profiles"), root, Kind::UserData,
            "Bookmarks, saved passwords, history, open tabs and extensions. They don't come back unless you sync.")
        .owners(owners)
        .guidance("Clear browsing data from the browser's settings instead to choose what goes."),
        review(&format!("{id}.on-device-model"), &format!("{browser}'s on-device AI model"),
            &format!("{root}/OptGuideOnDeviceModel"), Kind::Model,
            &format!("A language model of several gigabytes for built-in AI features. {browser} downloads it again while those features are on."))
        .owners(owners),
    ];
    for (folder, name) in CHROMIUM_PROFILE_CACHES {
        let id = format!("{id}.profile.{}", slug(folder));
        found.push(quit(cache(&id, &format!("{browser} {name}"), &format!("{root}/*/{folder}"), &again)));
    }
    for (folder, name) in CHROMIUM_SHARED_CACHES {
        let id = format!("{id}.{}", slug(folder));
        found.push(quit(cache(
            &id,
            &format!("{browser} {name}"),
            &format!("{root}/{folder}"),
            &format!("{browser} makes or downloads it again when needed."),
        )));
    }
    if let Some(path) = web_cache {
        found.push(quit(cache(&format!("{id}.caches"), &format!("{browser} web cache"), path, &again)));
    }
    found
}

/// Caches and downloads developer tools keep in the same place under home
/// on Linux and Windows.
fn shared_developer_tools() -> Vec<Entry> {
    use Kind::{AppSupport, Download, Model, UserData};
    vec![
        cache("npx.cache", "npx cache", ".npm/_npx", "Packages npx ran once. The next npx downloads what it needs."),
        cache(
            "bun.cache",
            "Bun install cache",
            ".bun/install/cache",
            "Packages Bun downloaded. The next install downloads what it needs.",
        )
        .command("bun pm cache rm"),
        cache("yarn.berry-cache", "Yarn cache (Berry)", ".yarn/berry/cache", "Packages Yarn downloaded."),
        cache(
            "gradle.caches",
            "Gradle caches",
            ".gradle/caches",
            "Dependencies and build results Gradle keeps. The next build downloads what it needs.",
        ),
        cache(
            "gradle.wrapper",
            "Gradle wrapper downloads",
            ".gradle/wrapper/dists",
            "Gradle versions projects asked for. Downloaded again when a project needs one.",
        ),
        review(
            "maven.repository",
            "Maven repository",
            ".m2/repository",
            Download,
            "Dependencies Maven downloaded. The next build downloads them again, except anything you installed locally with mvn install.",
        ),
        cache(
            "cargo.registry",
            "Cargo registry",
            ".cargo/registry",
            "Crates Cargo downloaded. The next build downloads what it needs.",
        )
        .action(CleanAction::Contents),
        cache(
            "cargo.git",
            "Cargo git checkouts",
            ".cargo/git",
            "Git dependencies Cargo cloned. Cloned again when a build needs them.",
        ),
        cache(
            "go.modules",
            "Go module cache",
            "go/pkg",
            "Modules Go downloaded. The next build downloads what it needs.",
        )
        .command("go clean -modcache -cache"),
        cache(
            "nuget.packages",
            "NuGet packages",
            ".nuget/packages",
            "Packages .NET projects restored. The next restore downloads what it needs.",
        )
        .command("dotnet nuget locals all --clear"),
        cache("rustup.downloads", "rustup downloads", ".rustup/downloads", "Partial toolchain downloads."),
        review(
            "rustup.toolchains",
            "Rust toolchains",
            ".rustup/toolchains",
            Download,
            "Installed Rust versions. rustup downloads one again when it's needed.",
        )
        .guidance("Remove the ones you don't use with rustup toolchain uninstall."),
        cache("android.cache", "Android SDK cache", ".android/cache", "Downloads the Android tools fetch again."),
        review(
            "android.avd",
            "Android emulators",
            ".android/avd",
            UserData,
            "Virtual devices with the apps and data in them. Android Studio can create new ones, empty.",
        )
        .owners(&["android-studio", "studio", "qemu-system-x86_64"]),
        review(
            "ollama.models",
            "Ollama models",
            ".ollama/models",
            Model,
            "Models you pulled. ollama pull downloads one again.",
        )
        .guidance("Remove single models with ollama rm."),
        review("lmstudio.models", "LM Studio models", ".lmstudio/models", Model, "Models you downloaded in LM Studio.")
            .owners(&["lm-studio", "LM Studio"]),
        cache(
            "huggingface.xet",
            "Hugging Face transfer cache",
            ".cache/huggingface/xet",
            "Pieces of files kept while downloading.",
        ),
        review(
            "huggingface.hub",
            "Hugging Face models",
            ".cache/huggingface",
            Model,
            "Models and datasets you downloaded. They download again when a program asks for them.",
        )
        .guidance("Pick single ones with hf cache delete."),
        review(
            "torch.hub",
            "PyTorch models",
            ".cache/torch",
            Model,
            "Model weights PyTorch downloaded. They download again when needed.",
        ),
        cache(
            "puppeteer.browsers",
            "Puppeteer browsers",
            ".cache/puppeteer",
            "Browsers Puppeteer downloaded for tests. The next install downloads them again.",
        ),
        cache(
            "cypress.cache",
            "Cypress versions",
            ".cache/Cypress",
            "Cypress apps downloaded for tests. cypress install downloads the one you need.",
        ),
        protected(
            "claude.home",
            "Claude Code's data",
            ".claude",
            AppSupport,
            "Your settings, sessions, memories and skills for Claude Code.",
        ),
        review(
            "claude.project-history",
            "Claude Code project transcripts",
            ".claude/projects/*",
            Kind::Log,
            "Conversations and tool logs for one project, and what Claude Code remembered about it. Removing it clears that project's history.",
        ),
        older_versions(
            "claude.cli-versions",
            "Claude Code CLI version",
            ".local/share/claude/versions/*",
            "A downloaded Claude Code program. Older versions beside the newest one are left over after upgrades.",
        ),
        older_versions(
            "cursor.agent-versions",
            "Cursor Agent CLI version",
            ".local/share/cursor-agent/versions/*",
            CURSOR_AGENT,
        )
        .owners(&["cursor", "Cursor"]),
        protected("codex.home", "Codex's data", ".codex", AppSupport, "Your settings and sessions for Codex."),
        review(
            "codex.archived-sessions",
            "Codex archived sessions",
            ".codex/archived_sessions",
            Kind::Log,
            "Conversations you archived in Codex. Removing them clears that history.",
        )
        .owners(&["codex", "Codex"]),
        review(
            "codex.sessions",
            "Codex session transcripts",
            ".codex/sessions",
            Kind::Log,
            "Your conversations with Codex. Removing them clears that history.",
        )
        .owners(&["codex", "Codex"]),
        review(
            "codex.packages",
            "Codex downloaded packages",
            ".codex/packages",
            Download,
            "Packages Codex downloaded, and downloads again as needed. If Codex itself was installed here, it has to be installed again.",
        )
        .owners(&["codex", "Codex"]),
        review(
            "vscode.extensions",
            "VS Code extensions",
            ".vscode/extensions",
            AppSupport,
            "Installed extensions. With Settings Sync, VS Code installs them again.",
        )
        .owners(&["code", "Visual Studio Code"]),
        review("cursor.extensions", "Cursor extensions", ".cursor/extensions", AppSupport, "Installed extensions.")
            .owners(&["cursor"]),
        cache(
            "vscode.server",
            "VS Code Server",
            ".vscode-server/bin",
            "Installed again the next time you connect to this computer from VS Code.",
        ),
        review(
            "lmstudio.cache-models",
            "LM Studio models",
            ".cache/lm-studio/models",
            Model,
            "Models you downloaded in LM Studio.",
        )
        .owners(&["lm-studio", "LM Studio"]),
        review("mlx.models", "MLX models", ".cache/mlx", Model, "Models you downloaded for MLX."),
        cache("t3code.logs", "T3 Code logs", ".t3/userdata/logs", "T3 Code writes new ones as it runs.")
            .action(CleanAction::Contents)
            .owners(&["t3code", "T3 Code"])
            .quit_first(),
    ]
}

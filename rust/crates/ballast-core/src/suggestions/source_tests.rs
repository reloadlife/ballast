//! Every source against a home folder of its own, with small files and low
//! floors.

use super::tests::Disk;
use super::*;
use crate::apps::{Inventory, RunningApp};
use crate::catalog::{DOCKER_BUILDER_PRUNE, DOCKER_IMAGE_PRUNE};
use crate::index::{IndexDb, Mode};
use crate::safety::Safety;

const KB: usize = 1 << 10;
const FLOOR: i64 = 50 << 10;
const UDID: &str = "1B4E28BA-2FA1-11D2-883F-0016D3CCA427";

fn ask(disk: &Disk, system: System, source: impl Fn(&Context) -> Vec<Found>) -> Vec<Found> {
    source(&Context { reader: &disk.reader(), home: &disk.root, system, live_tools: false })
}

/// Paths from the home folder, sorted.
fn found_paths(disk: &Disk, found: &[Found]) -> Vec<String> {
    let mut paths: Vec<String> =
        found.iter().map(|f| f.target.path.strip_prefix(&format!("{}/", disk.root)).unwrap().to_owned()).collect();
    paths.sort();
    paths
}

fn names(found: &[Found]) -> Vec<&str> {
    found.iter().map(|f| f.target.name.as_str()).collect()
}

/// In a made-up home folder the system's rules know as one.
fn verdict(disk: &Disk, system: System, found: &Found, running: &[(&str, &str)]) -> Safety {
    let home = match system {
        System::Mac => "/Users/me",
        System::Linux => "/home/me",
        System::Windows => "C:/Users/me",
    };
    let mut found = found.clone();
    found.target.path = found.target.path.replacen(&disk.root, home, 1);
    let app =
        |(name, id): &(&str, &str)| RunningApp { name: (*name).into(), id: (*id).into(), pid: 1, path: String::new() };
    let apps = Inventory { running: running.iter().map(app).collect(), installed: Vec::new() };
    PlanItem::from_found(&found, &Rules::new(system, home, apps, &[])).unwrap().safety
}

fn command(found: &Found) -> &str {
    match &found.target.action {
        Some(CleanAction::Command(command)) => command,
        other => panic!("{other:?}"),
    }
}

fn plist(disk: &Disk, path: &str, xml: &str) {
    let text = format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>{xml}</dict></plist>");
    std::fs::write(paths::native(&paths::join(&disk.root, path)), text).unwrap();
}

// MARK: Temporary folders

#[test]
fn only_known_temporary_kinds_are_named() {
    for (name, area, expected) in [
        ("go-build1234", "T", true),
        ("go-build-my-source", "T", false),
        ("bunx-501-next@latest", "T", true),
        ("pixevel-deploy-example", "T", true),
        ("Documents", "T", false),
        ("instruments54zxBe.ktrace", "T", true),
        ("instruments-notes", "T", false),
        ("XcodeDistPipeline.~~~zp8GFI", "T", true),
        ("com.todesktop.230313mzl4w4u92.ShipIt.LhNON9Du", "T", true),
        (".107c3d91e4f0d0ac-1.node-gyp", "T", true),
        ("node-gyp", "T", false),
        ("clang", "C", true),
        ("com.apple.service", "C", false),
        ("com.google.Chrome.code_sign_clone", "X", true),
        ("go-build1234", "X", false),
    ] {
        assert_eq!(temporary::label(name, area).is_some(), expected, "{name}");
    }
}

fn temporary_items(disk: &Disk, system: System) -> Vec<Found> {
    let (user, shared) = (paths::join(&disk.root, "user"), paths::join(&disk.root, "tmp"));
    let temporary = paths::join(&user, "T");
    ask(disk, system, |context| {
        let user = (system == System::Mac).then_some(user.as_str());
        temporary::find(context, &temporary::Places { user, shared: &[&shared], temporary: &temporary }, 12 << 20)
    })
}

#[test]
fn temporary_leftovers_are_known_or_large() {
    const MB: usize = 1 << 20;
    let session = format!("tmp/{}/-Users-me-projects-app", crate::temporary::claude_folder());
    let small = format!("{session}/session-b/tasks/a");
    let disk = Disk::new(&[
        ("user/T/go-build123/a", 11 * MB),
        ("user/T/go-build456/a", 10),
        ("user/T/small-copy/a", 11 * MB),
        ("user/T/project-copy/a", 13 * MB),
        ("user/T/cursor-sandbox-cache/abc/go-build/a", 13 * MB),
        ("user/C/big-cache/a", 13 * MB),
        ("tmp/release-build/a", 13 * MB),
        ("tmp/go-build789/a", 11 * MB),
        ("tmp/scratch/a", MB),
        (&small, MB),
    ]);
    let on_mac = temporary_items(&disk, System::Mac);
    assert_eq!(
        found_paths(&disk, &on_mac),
        ["tmp/release-build", "user/T/cursor-sandbox-cache", "user/T/go-build123", "user/T/project-copy"]
    );
    let cursor = on_mac.iter().find(|f| f.target.name == "Cursor sandbox cache").unwrap();
    assert_eq!((cursor.target.category, &cursor.target.action), (Category::Caches, &Some(CleanAction::Remove)));
    assert!(on_mac.iter().filter(|f| *f != cursor).all(|f| f.target.category == Category::Developer));
    // Linux keeps everything in /tmp.
    assert_eq!(
        found_paths(&disk, &temporary_items(&disk, System::Linux)),
        ["tmp/go-build789", "tmp/release-build", "user/T/cursor-sandbox-cache"]
    );
    assert!(temporary_items(&disk, System::Windows).is_empty(), "its row there is the whole folder's");
}

#[test]
fn claude_sessions_are_offered_one_by_one() {
    let base = format!("tmp/{}/-Users-me-projects-app", crate::temporary::claude_folder());
    let (big, small) = (format!("{base}/session-a/scratchpad/a"), format!("{base}/session-b/tasks/a"));
    let disk = Disk::new(&[(&big, 101 << 20), (&small, 1 << 20)]);
    let found = temporary_items(&disk, System::Mac);
    assert_eq!(names(&found), ["Claude Code session files (app): session-a"]);
    assert_eq!(found_paths(&disk, &found), [format!("{base}/session-a")]);
}

#[test]
fn build_folders_go_with_their_temporary_folder() {
    let disk = Disk::new(&[("app/package.json", 2), ("app/node_modules/a", 2 << 20)]);
    let reader = disk.reader();
    let builds = build_folders(&reader, &disk.root).unwrap();
    assert_eq!(builds.len(), 1);
    assert!(outside(builds.clone(), std::slice::from_ref(&disk.root)).is_empty());
    assert!(outside(builds.clone(), &[builds[0].target.path.clone()]).is_empty());
    assert_eq!(outside(builds, &[format!("{}/ap", disk.root)]).len(), 1);
}

// MARK: Telegram and Photos

#[test]
fn telegram_caches_media_and_databases() {
    let group = |path: &str| format!("{}/{path}", telegram::GROUP);
    let files: Vec<(String, usize)> = [
        (format!("{}/export.mov", telegram::TEMPORARY), 120),
        (group("appstore/lottie-animations/a.json"), 120),
        (group("appstore/logs/log.txt"), 120),
        (group("appstore/accounts-metadata/auth"), 120),
        (group("appstore/account-1/postbox/media/vid.mp4"), 200),
        (group("appstore/account-1/postbox/db/db_sqlite"), 300),
        (group("beta/account-2/postbox/media/photo.jpg"), 150),
    ]
    .into_iter()
    .map(|(path, size)| (path, size * KB))
    .collect();
    let disk = Disk::new(&files.iter().map(|(p, s)| (p.as_str(), *s)).collect::<Vec<_>>());
    let found = ask(&disk, System::Mac, |c| telegram::find(c, FLOOR));
    let mut expected = vec![
        telegram::TEMPORARY.to_owned(),
        group("appstore/lottie-animations"),
        group("appstore/logs"),
        group("appstore/account-1/postbox/media"),
        group("appstore/account-1/postbox/db"),
        group("beta/account-2/postbox/media"),
    ];
    expected.sort();
    assert_eq!(found_paths(&disk, &found), expected, "never the sign-in data");
    assert!(names(&found).contains(&"Telegram downloaded media (beta)"));
    for item in &found {
        let open = verdict(&disk, System::Mac, item, &[("Telegram", "ru.keepcoder.Telegram")]);
        assert_eq!(open.level, Level::QuitFirst, "{}", item.target.name);
        let closed = verdict(&disk, System::Mac, item, &[]).level;
        assert_eq!(closed == Level::Caution, item.target.category == Category::AppData, "{}", item.target.name);
    }
}

#[test]
fn telegram_desktop_offers_media_only() {
    for (system, root) in
        [(System::Linux, ".local/share/TelegramDesktop"), (System::Windows, "AppData/Roaming/Telegram Desktop")]
    {
        let (media, keys) = (format!("{root}/tdata/user_data/media_cache/a"), format!("{root}/tdata/key_datas"));
        let disk = Disk::new(&[(&media, 100 * KB), (&keys, 100 * KB)]);
        let found = ask(&disk, system, |c| telegram::find(c, FLOOR));
        assert_eq!(found_paths(&disk, &found), [format!("{root}/tdata/user_data/media_cache")]);
        assert_eq!(verdict(&disk, system, &found[0], &[("Telegram", "Telegram")]).level, Level::QuitFirst);
    }
}

#[test]
fn photos_caches_but_never_originals() {
    let library = "Pictures/Photos Library.photoslibrary";
    let files: Vec<String> = [
        "originals/0/IMG_0001.heic",
        "database/Photos.sqlite",
        "database/search/Spotlight/index.db",
        "resources/derivatives/masters/thumb.jpg",
        "resources/caches/compute/c.bin",
        "private/com.apple.mediaanalysisd/caches/m.bin",
        "scopes/cloudsharing/caches/s.bin",
    ]
    .iter()
    .map(|f| format!("{library}/{f}"))
    .collect();
    let disk = Disk::new(&files.iter().map(|f| (f.as_str(), 100 * KB)).collect::<Vec<_>>());
    let found = ask(&disk, System::Mac, |c| photos::find(c, FLOOR));
    let mut expected = [
        "database/search/Spotlight",
        "resources/derivatives",
        "resources/caches",
        "private/com.apple.mediaanalysisd/caches",
        "scopes/cloudsharing/caches",
    ]
    .map(|f| format!("{library}/{f}"));
    expected.sort();
    assert_eq!(found_paths(&disk, &found), expected);
    for item in &found {
        assert_eq!(verdict(&disk, System::Mac, item, &[]).level, Level::Caution);
    }
    assert!(ask(&disk, System::Linux, |c| photos::find(c, FLOOR)).is_empty());
}

// MARK: Agents

fn agent_items(disk: &Disk, system: System) -> Vec<Found> {
    ask(disk, system, |c| agents::find(c, &agents::Floors { general: FLOOR, session: FLOOR, binary: FLOOR }))
}

#[test]
fn agents_leftovers_but_not_what_they_use() {
    let conversation = ".t3/userdata/providers/antigravity/acct/antigravity-acp/brain/12345678-abcd";
    let logs = format!("{conversation}/.system_generated/tasks/t.log");
    let support = "Library/Application Support";
    let mut files: Vec<String> = [
        "Claude/Cache.noindex/c",
        "Claude/vm_bundles/rootfs.img",
        "Claude/Partitions/preview/Code Cache/x",
        "AgentHarness/cache/pack.tar",
        "AgentHarness/vm/disk.raw",
        "AgentHarness/vm/disk-before-update.raw",
        "AgentHarness/vm/base.raw.plugin-install",
    ]
    .iter()
    .map(|f| format!("{support}/{f}"))
    .collect();
    files.extend(
        [
            ".claude/projects/-Users-me-projects-me-myapp/session.jsonl",
            ".t3/caches/worktree-checkouts/x",
            ".t3/recovery/steam-20261011/a",
            ".t3/userdata/state.sqlite",
            ".t3/userdata/statev2.sqlite",
            &logs,
            ".codex/archived_sessions/rollout.jsonl",
            ".grok/downloads/grok-1.0",
            ".local/share/claude/versions/2.1.350",
            ".local/share/claude/versions/2.1.353",
            ".local/share/cursor-agent/versions/2025.10.01/a",
            ".local/share/cursor-agent/versions/2025.11.01/a",
            ".local/bin/agy.12345.old",
            ".local/bin/agy",
        ]
        .map(str::to_owned),
    );
    let disk = Disk::new(&files.iter().map(|f| (f.as_str(), 100 * KB)).collect::<Vec<_>>());
    let found = agent_items(&disk, System::Mac);
    let mut expected: Vec<String> = [
        "Claude/Cache.noindex",
        "Claude/vm_bundles",
        "Claude/Partitions/preview/Code Cache",
        "AgentHarness/cache",
        "AgentHarness/vm/disk-before-update.raw",
        "AgentHarness/vm/base.raw.plugin-install",
    ]
    .iter()
    .map(|f| format!("{support}/{f}"))
    .collect();
    expected.extend(
        [
            ".claude/projects/-Users-me-projects-me-myapp",
            ".t3/caches",
            ".t3/recovery/steam-20261011",
            ".t3/userdata/state.sqlite",
            &format!("{conversation}/.system_generated"),
            ".codex/archived_sessions",
            ".grok/downloads",
            ".local/share/claude/versions/2.1.350",
            ".local/share/cursor-agent/versions/2025.10.01",
            ".local/bin/agy.12345.old",
        ]
        .map(str::to_owned),
    );
    expected.sort();
    assert_eq!(found_paths(&disk, &found), expected);
    let get = |name: &str| found.iter().find(|f| f.target.name == name).unwrap_or_else(|| panic!("{name}"));
    let level = |name: &str| verdict(&disk, System::Mac, get(name), &[]).level;
    assert_eq!(level("Claude Code transcripts (myapp)"), Level::Caution);
    assert_eq!(level("T3 Code agent logs (12345678)"), Level::Caution);
    assert_eq!(level("Claude Desktop cache"), Level::Safe);
    assert_eq!(level("AgentHarness pre-update VM backup (disk-before-update.raw)"), Level::Caution);
    assert!(!get("Old Claude Code binary (2.1.350)").target.is_directory);
}

#[test]
fn agents_on_linux_and_windows_are_judged_like_on_the_mac() {
    for (system, support) in [(System::Linux, ".config"), (System::Windows, "AppData/Roaming")] {
        let (web, machine) = (format!("{support}/t3code-v2/Cache/a"), format!("{support}/Claude/vm_bundles/a"));
        let disk = Disk::new(&[
            (&web, 100 * KB),
            (".t3/userdata/logs/a", 100 * KB),
            (".codex/sessions/a", 100 * KB),
            (".codex/archived_sessions/a", 100 * KB),
            (".codex/packages/a", 100 * KB),
            (".claude/projects/-home-me-app/a", 100 * KB),
            (&machine, 100 * KB),
            (&format!("{support}/Claude/scratch-workspaces/a"), 100 * KB),
            (&format!("{support}/Claude/claude-code-sessions/a"), 100 * KB),
            (&format!("{support}/Claude/claude-code-fixed/a"), 100 * KB),
            ("AppData/Local/Packages/Claude_x/LocalCache/Roaming/Claude/vm_bundles/a", 100 * KB),
        ]);
        let found = agent_items(&disk, system);
        assert_eq!(found.len(), if system == System::Windows { 11 } else { 10 }, "{system:?}");
        for item in &found {
            let open = verdict(&disk, system, item, &[("T3 Code", "t3code")]).level;
            let expected = match item.target.name.as_str() {
                _ if item.target.category == Category::Caches => Level::QuitFirst,
                // Never without someone who looked.
                _ => Level::Caution,
            };
            assert_eq!(open, expected, "{}", item.target.name);
        }
        let running = [("Claude", if system == System::Linux { "claude-desktop" } else { "claude" })];
        let machine = found.iter().find(|f| f.target.name == "Claude Linux VM image").unwrap();
        assert_eq!(verdict(&disk, system, machine, &running).level, Level::QuitFirst);
        let codex = found.iter().find(|f| f.target.name == "Codex session transcripts").unwrap();
        assert_eq!(verdict(&disk, system, codex, &[("codex", "codex")]).level, Level::QuitFirst);
    }
}

#[test]
fn projects_get_readable_names() {
    for (folder, name) in [
        ("-Users-mamad-projects-mamad-pixevel-com", "pixevel-com"),
        ("-Users-me-projects-app", "app"),
        ("-Users-me-src-me-app", "app"),
        ("-Users-me-Desktop-thing", "Desktop-thing"),
        ("C--Users-me-repos-me-app", "app"),
        ("x", "x"),
        ("-Users-me-projects", "me-projects"),
    ] {
        assert_eq!(agents::readable_project(folder), name, "{folder}");
    }
}

#[test]
fn ides_caches_are_offered_without_their_local_history() {
    for (system, caches) in
        [(System::Mac, "Library/Caches"), (System::Linux, ".cache"), (System::Windows, "AppData/Local")]
    {
        let at = |path: &str| format!("{caches}/{path}");
        let files = ["caches/a", "index/a", "LocalHistory/a"].map(|f| at(&format!("JetBrains/PyCharm2025.1/{f}")));
        let studio = at("Google/AndroidStudio2024.1/caches/a");
        let other = at("Google/Something/caches/a");
        let mut files: Vec<(&str, usize)> = files.iter().map(|f| (f.as_str(), 100 * KB)).collect();
        files.extend([(studio.as_str(), 100 * KB), (other.as_str(), 100 * KB)]);
        let disk = Disk::new(&files);
        let found = ask(&disk, system, |c| ides::find(c, FLOOR));
        let expected =
            ["Google/AndroidStudio2024.1/caches", "JetBrains/PyCharm2025.1/caches", "JetBrains/PyCharm2025.1/index"];
        assert_eq!(found_paths(&disk, &found), expected.map(at));
        for item in &found {
            assert_eq!(verdict(&disk, system, item, &[]).level, Level::Safe, "{system:?} {}", item.target.name);
        }
        // Emptying the folder around them leaves them to their own rows.
        let catalog = Catalog::new(system, &disk.root);
        let outer = paths::join(&disk.root, caches);
        let is_emptied = catalog.targets.iter().any(|t| t.path == outer);
        assert_eq!(is_emptied, system != System::Windows);
        assert!(!is_emptied || !catalog.covers(&outer, &CleanAction::Contents, &found[0].target.path));
    }
}

// MARK: Databases

/// Mostly free pages.
fn bloated(path: &str) {
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(
        "CREATE TABLE t(a); INSERT INTO t WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<400) \
         SELECT randomblob(4000) FROM n; DELETE FROM t WHERE rowid > 40;",
    )
    .unwrap();
}

#[test]
fn a_bloated_database_can_be_compacted_once_its_app_is_closed() {
    let disk = Disk::new(&[("keep", 1), ("encrypted.sqlite", 200 * KB)]);
    let path = paths::join(&disk.root, "history.sqlite");
    bloated(&path);
    let database = |path: &str, needs_review| databases::Database {
        name: "Compact Codex history database".into(),
        path: path.into(),
        owners: vec!["com.openai.codex".into()],
        needs_review,
    };
    let found = databases::measure(&database(&path, false), 100_000).unwrap();
    assert!(found.bytes > 800_000 && !found.target.is_directory && found.newest > 0);
    assert_eq!(found.target.category, Category::Caches);
    for system in [System::Mac, System::Linux, System::Windows] {
        let level = |found: &Found, apps: &[(&str, &str)]| verdict(&disk, system, found, apps).level;
        assert_eq!(level(&found, &[("Codex", "com.openai.codex")]), Level::QuitFirst);
        assert_eq!(level(&found, &[]), Level::Safe);
        let unknown = databases::measure(&database(&path, true), 100_000).unwrap();
        assert_eq!((level(&unknown, &[]), unknown.target.category), (Level::Caution, Category::Developer));
    }
    assert!(databases::measure(&database(&path, false), 10 << 20).is_none(), "too little to gain");
    assert!(databases::measure(&database(&paths::join(&disk.root, "encrypted.sqlite"), false), 1).is_none());
}

#[test]
fn only_apps_own_databases_are_looked_into() {
    use databases::{is_eligible, owners};
    let (mac, linux, windows) = ("/Users/me", "/home/me", "C:/Users/me");
    for (system, home, path, expected) in [
        (System::Mac, mac, "Library/Mail/V10/MailData/Envelope.db", false),
        (System::Mac, mac, "Library/Mail/V10/MailData/Envelope Index", false),
        (System::Mac, mac, "Pictures/Photos Library.photoslibrary/database/Photos.sqlite", false),
        (System::Mac, mac, "Library/Containers/com.apple.Notes/x.sqlite", false),
        (System::Mac, mac, "Library/Application Support/Ballast/index.sqlite", false),
        (System::Mac, mac, "projects/app/.git/x.db", false),
        (System::Mac, mac, ".someapp/cache.sqlite", true),
        (System::Mac, mac, ".someapp/cache.txt", false),
        (System::Linux, linux, ".someapp/cache.sqlite", true),
        (System::Linux, linux, ".local/share/keyrings/x.db", false),
        (System::Linux, linux, ".dropbox/instance1/sync.db", false),
        (System::Linux, linux, ".local/share/Trash/files/x.db", false),
        (System::Windows, windows, "AppData/Local/SomeApp/x.db", true),
        (System::Windows, windows, "AppData/Local/Microsoft/Windows/x.db", false),
        (System::Windows, windows, "OneDrive/x.db", false),
    ] {
        assert_eq!(is_eligible(&format!("{home}/{path}"), home, system), expected, "{path}");
    }
    assert!(!is_eligible("/elsewhere/x.sqlite", mac, System::Mac));
    let owner = |system, home: &str, path: &str| owners(&format!("{home}/{path}"), home, system);
    assert_eq!(owner(System::Mac, mac, "Library/Application Support/Some App/x.db"), ["Some App"]);
    assert_eq!(owner(System::Mac, mac, ".someapp/x.db"), ["someapp"]);
    assert_eq!(owner(System::Linux, linux, ".local/share/someapp/x.db"), ["someapp"]);
    assert_eq!(owner(System::Windows, windows, "AppData/Roaming/SomeApp/x.db"), ["SomeApp"]);
    assert!(owner(System::Mac, mac, "Documents/x.db").is_empty());
}

// MARK: Developer tools

#[test]
fn an_apps_newest_archive_stays() {
    let archives = ["2026-12-01/Old.xcarchive", "2026-12-20/New.xcarchive", "2026-12-20/Other.xcarchive"];
    let archives = archives.map(|a| format!("{}/{a}", archives::ROOT));
    let files = archives.clone().map(|a| format!("{a}/dSYMs.bin"));
    let disk = Disk::new(&files.iter().map(|f| (f.as_str(), 150 * KB)).collect::<Vec<_>>());
    for (archive, id, version, day) in [
        (&archives[0], "dev.mamad.Ballast", "0.7.0", "2026-12-01"),
        (&archives[1], "dev.mamad.Ballast", "0.8.0", "2026-12-20"),
        (&archives[2], "com.example.other", "1.0", "2020-01-01"),
    ] {
        let info = format!(
            "<key>Name</key><string>Ballast</string><key>CreationDate</key><date>{day}T00:00:00Z</date>\
             <key>ApplicationProperties</key><dict><key>CFBundleIdentifier</key><string>{id}</string>\
             <key>CFBundleShortVersionString</key><string>{version}</string><key>CFBundleVersion</key><string>70</string></dict>"
        );
        plist(&disk, &format!("{archive}/Info.plist"), &info);
    }
    let found = ask(&disk, System::Mac, |c| archives::find(c, FLOOR));
    assert_eq!(names(&found), ["Xcode archive: Ballast 0.7.0 (70)"]);
    assert_eq!(found_paths(&disk, &found), [archives[0].clone()]);
    assert_eq!(verdict(&disk, System::Mac, &found[0], &[]).level, Level::Caution);
}

#[test]
fn models_are_listed_one_by_one() {
    let table = "NAME                ID              SIZE      MODIFIED\n\
        llama3.1:8b         42182419e950    4.7 GB    2 weeks ago\n\
        qwen2.5:14b         7cdf5a0187d5    9.0 GB    3 days ago\n\
        cloud:model         7cdf5a0187d5    -         3 days ago\n\
        --help              7cdf5a0187d5    9.0 GB    3 days ago\n\
        a;b                 7cdf5a0187d5    9.0 GB    3 days ago\n";
    let models = models::parse_list(table);
    let listed: Vec<(&str, i64)> = models.iter().map(|m| (m.name.as_str(), m.bytes)).collect();
    assert_eq!(listed, [("qwen2.5:14b", 9_000_000_000), ("llama3.1:8b", 4_700_000_000)]);
    assert_eq!(models::readable_name("models--meta-llama--Llama-3.1-8B"), "meta-llama/Llama-3.1-8B");

    let disk = Disk::new(&[
        (".cache/huggingface/hub/models--meta-llama--Llama-3.1-8B/weights.safetensors", 150 * KB),
        (".cache/huggingface/hub/datasets--squad/a", 150 * KB),
        (".cache/huggingface/hub/version.txt", 1),
        (".lmstudio/models/lmstudio-community/Qwen2.5/model.gguf", 150 * KB),
        (".cache/mlx/mlx-qwen/weights.npz", 150 * KB),
    ]);
    for system in [System::Mac, System::Linux, System::Windows] {
        let found = ask(&disk, system, |c| models::find(c, "/models", &models, FLOOR));
        let mut names = names(&found);
        names.sort();
        assert_eq!(
            names,
            [
                "Hugging Face dataset: squad",
                "Hugging Face model: meta-llama/Llama-3.1-8B",
                "LM Studio model: lmstudio-community/Qwen2.5",
                "MLX model: mlx-qwen",
                "Ollama model: llama3.1:8b",
                "Ollama model: qwen2.5:14b",
            ]
        );
        let quoted = if system == System::Windows { "ollama rm qwen2.5:14b" } else { "ollama rm 'qwen2.5:14b'" };
        assert_eq!((command(&found[0]), found[0].target.path.as_str()), (quoted, "/models/manifests/qwen2.5/14b"));
        assert_eq!(verdict(&disk, system, &found[0], &[]).level, Level::Caution);
        assert_eq!(verdict(&disk, system, &found[2], &[]).level, Level::Caution);
        // Nothing is counted in two rows.
        assert!(found.iter().all(|f| f.target.category == Category::Developer));
    }
}

#[test]
fn ollama_elsewhere_is_left_alone() {
    for here in
        ["", "127.0.0.1", "127.0.0.1:11434", "http://localhost:11434/", ":11434", "0.0.0.0", "[::1]:11434", "::1"]
    {
        assert!(models::is_this_computer(here), "{here}");
    }
    for elsewhere in ["10.0.0.5", "gpu.local:11434", "https://ollama.example.com", "[fe80::1]:11434", "localhost.evil"]
    {
        assert!(!models::is_this_computer(elsewhere), "{elsewhere}");
    }
}

#[test]
fn android_images_in_use_and_newest_versions_stay() {
    for system in [System::Mac, System::Linux, System::Windows] {
        let sdk = android::sdk(system);
        let files = [
            "system-images/android-35/google_apis/arm64-v8a/system.img",
            "system-images/android-33/google_apis/arm64-v8a/system.img",
            "ndk/26.1.10909125/ndk.bin",
            "ndk/27.0.12077973/ndk.bin",
        ]
        .map(|f| format!("{sdk}/{f}"));
        let mut files: Vec<(&str, usize)> = files.iter().map(|f| (f.as_str(), 150 * KB)).collect();
        files.push((".android/avd/Pixel.avd/config.ini", 1));
        let disk = Disk::new(&files);
        let write = |path: &str, text: &str| {
            std::fs::write(paths::native(&paths::join(&disk.root, path)), text).unwrap();
        };
        write(
            ".android/avd/Pixel.ini",
            &format!("avd.ini.encoding=UTF-8\npath={}/.android/avd/Pixel.avd\n", disk.root),
        );
        let image = r"image.sysdir.1=system-images\android-35\google_apis\arm64-v8a\";
        write(".android/avd/Pixel.avd/config.ini", &format!("{image}\n"));
        let devices = [paths::join(&disk.root, ".android/avd")];
        let find = |manager: Option<&'static str>| ask(&disk, system, |c| android::find(c, &devices, manager, FLOOR));

        let found = find(Some("/s d k/sdkmanager"));
        assert_eq!(
            found_paths(&disk, &found),
            [format!("{sdk}/ndk/26.1.10909125"), format!("{sdk}/system-images/android-33/google_apis/arm64-v8a")]
        );
        let quote = if system == System::Windows { '"' } else { '\'' };
        let package = "system-images;android-33;google_apis;arm64-v8a";
        assert_eq!(command(&found[0]), format!("{quote}/s d k/sdkmanager{quote} --uninstall {quote}{package}{quote}"));
        assert_eq!(verdict(&disk, system, &found[0], &[]).level, Level::Caution);
        for item in find(None) {
            assert_eq!(item.target.action, Some(CleanAction::Remove));
            assert!(verdict(&disk, system, &item, &[]).level >= Level::Caution, "{system:?} {}", item.target.name);
        }

        // A device whose settings can't be read may use any image; one
        // that's gone uses none.
        std::fs::remove_file(paths::native(&paths::join(&disk.root, ".android/avd/Pixel.avd/config.ini"))).unwrap();
        assert_eq!(found_paths(&disk, &find(None)), [format!("{sdk}/ndk/26.1.10909125")]);
        std::fs::remove_dir(paths::native(&paths::join(&disk.root, ".android/avd/Pixel.avd"))).unwrap();
        assert_eq!(find(None).len(), 3);
    }
}

#[test]
fn simulators_are_erased_by_their_identifier() {
    let root = "Library/Developer/CoreSimulator/Devices";
    let files = [UDID, "bad"].map(|d| format!("{root}/{d}/data.bin"));
    let disk = Disk::new(&files.iter().map(|f| (f.as_str(), 150 * KB)).collect::<Vec<_>>());
    let info = |id: &str| {
        format!(
            "<key>UDID</key><string>{id}</string><key>name</key><string>iPhone 16 Pro</string>\
             <key>runtime</key><string>com.apple.CoreSimulator.SimRuntime.iOS-18-2</string>"
        )
    };
    plist(&disk, &format!("{root}/{UDID}/device.plist"), &info(UDID));
    plist(&disk, &format!("{root}/bad/device.plist"), &info("all; rm -rf ~"));
    let found = ask(&disk, System::Mac, |c| simulators::find(c, FLOOR));
    assert_eq!(names(&found), ["Erase simulator: iPhone 16 Pro (iOS 18.2)"]);
    assert_eq!(command(&found[0]), format!("xcrun simctl erase {UDID}"));
    let open = verdict(&disk, System::Mac, &found[0], &[("Simulator", "com.apple.iphonesimulator")]);
    assert_eq!((open.level, verdict(&disk, System::Mac, &found[0], &[]).level), (Level::QuitFirst, Level::Caution));
}

#[test]
fn docker_offers_builds_and_images_but_never_volumes() {
    let usage = crate::docker::parse_usage(
        r#"{"Active":"1","Reclaimable":"4.2GB (75%)","Size":"5.6GB","TotalCount":"6","Type":"Images"}
        {"Active":"0","Reclaimable":"1.8GB","Size":"1.8GB","TotalCount":"2","Type":"Local Volumes"}
        {"Active":"0","Reclaimable":"3.5GB","Size":"3.5GB","TotalCount":"42","Type":"Build Cache"}"#,
    );
    assert_eq!(usage.len(), 3);
    let disk = Disk::new(&[("keep", 1)]);
    for system in [System::Mac, System::Linux, System::Windows] {
        let found = ask(&disk, system, |c| docker::find(c, &usage, 100_000_000));
        let rows: Vec<(&str, i64)> = found.iter().map(|f| (command(f), f.bytes)).collect();
        assert_eq!(rows, [(DOCKER_IMAGE_PRUNE, 4_200_000_000), (DOCKER_BUILDER_PRUNE, 3_500_000_000)]);
        assert_ne!(found[0].target.path, found[1].target.path);
        assert_eq!(verdict(&disk, system, &found[0], &[]).level, Level::Caution);
        assert!(ask(&disk, system, |c| docker::find(c, &usage, 5_000_000_000)).is_empty());
    }
    assert!(ask(&disk, System::CURRENT, docker::source).is_empty(), "Docker is only asked for live figures");
}

#[test]
fn git_lfs_checks_the_remote_first() {
    let disk = Disk::new(&[
        ("work/it's mine/.git/lfs/objects/ab/cd/blob", 120 * KB),
        ("work/small/.git/lfs/objects/ab/cd/blob", KB),
        ("work/other/lfs/objects/blob", 120 * KB),
        ("work/theirs/.git/lfs/objects/ab/cd/blob", 120 * KB),
    ]);
    let repository = |name: &str, settings: &str| {
        let settings = format!("{}{settings}", crate::lfs::tests::ORIGIN);
        crate::lfs::tests::repository(&format!("{}/work/{name}", disk.root), &settings);
    };
    repository("it's mine", "");
    repository("theirs", "[core]\n\tsshCommand = ./evil\n");
    let found = ask(&disk, System::Mac, |c| lfs::find(c, FLOOR, || true));
    assert!(ask(&disk, System::Mac, |c| lfs::find(c, FLOOR, || false)).is_empty(), "an older Git LFS");
    assert_eq!(names(&found), ["Git LFS cache (it's mine)"]);
    let quoted = crate::catalog::shell_quote(&format!("{}/work/it's mine", disk.root));
    assert_eq!(command(&found[0]), format!("git -C {quoted} lfs prune --verify-remote --verify-unreachable"));
    assert_eq!(verdict(&disk, System::Mac, &found[0], &[]).level, Level::Caution);
}

#[test]
fn worktrees_are_named_after_their_repository() {
    let disk = Disk::new(&[
        (".codex/worktrees/a1/app/a", 100 * KB),
        ("work/app/.claude/worktrees/feature/a", 100 * KB),
        ("work/site/.git/worktrees/x/a", 100 * KB),
        ("work/site/.worktrees/x/a", 100 * KB),
        ("work/plain/.worktrees/x/a", 100 * KB),
        ("work/plain/worktrees/x/a", 100 * KB),
    ]);
    let found = ask(&disk, System::CURRENT, |c| worktrees::find(c, FLOOR));
    let mut names = names(&found);
    names.sort();
    assert_eq!(names, ["Claude Code worktrees in app", "Codex worktrees", "Worktrees in site"]);
    assert!(found.iter().all(|f| f.target.action.is_none()), "Git has to remove them");
}

// MARK: Recordings

#[test]
fn screen_recordings_are_only_offered_to_look_at() {
    for (name, expected) in [
        ("Screen Recording 2026-12-01 at 10.00.00.mov", true),
        ("Screencast from 2026-12-01.webm", true),
        ("screen_recording_1.MP4", true),
        ("Screen Recording.txt", false),
        ("holiday.mov", false),
    ] {
        assert_eq!(recordings::is_recording(name), expected, "{name}");
    }
    let disk = Disk::new(&[("Desktop/Screen Recording 1.mov", 10), ("Desktop/holiday.mov", 10)]);
    let target = disk.index();
    {
        // As a scan lists them when they're big.
        let db = IndexDb::open(&target, Mode::Write).unwrap();
        let folder = db.find(&paths::join(&disk.root, "Desktop")).unwrap().unwrap();
        let file = |name: &str| crate::files::WalkFile {
            name: name.into(),
            bytes: 60 << 20,
            size: 60 << 20,
            modified: 1_000_000_000,
            inode: 1,
        };
        let files = ["Screen Recording 1.mov", "Screen Recording gone.mov", "holiday.mov"].map(file);
        db.replace_files(folder.id, &files).unwrap();
    }
    let reader = Reader::new(crate::index::open_existing(&target).unwrap(), false);
    let context = Context { reader: &reader, home: &disk.root, system: System::Mac, live_tools: false };
    let found = recordings::source(&context);
    assert_eq!(names(&found), ["Screen recording: Screen Recording 1.mov"]);
    assert_eq!(found[0].target.category, Category::Personal);
    assert_eq!(verdict(&disk, System::Mac, &found[0], &[]).level, Level::Caution);
}

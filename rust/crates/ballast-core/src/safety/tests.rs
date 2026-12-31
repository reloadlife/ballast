//! The rules that decide what may be deleted. A regression here can cost
//! someone their data, so every protected area gets a test. All of them run
//! on every system, with a made-up home folder.

use Level::{Blocked, Caution, QuitFirst, Safe};

use super::*;
use crate::apps::InstalledApp;

fn home(system: System) -> &'static str {
    match system {
        System::Mac => "/Users/me",
        System::Linux => "/home/me",
        System::Windows => "C:/Users/me",
    }
}

fn rules(system: System, apps: Inventory, protected: &[&str]) -> Rules<'static> {
    let protected: Vec<String> = protected.iter().map(|p| format!("{}{p}", home(system))).collect();
    Rules::new(system, home(system), apps, &protected)
}

/// Paths starting with "~" are in the home folder.
fn check(system: System, apps: &Inventory, cases: &[(&str, Level)]) {
    let rules = rules(system, apps.clone(), &[]);
    let mut wrong = Vec::new();
    for (path, expected) in cases {
        let safety = rules.assess(&path.replacen('~', home(system), 1), !path.contains("/file"));
        assert!(!safety.reason.is_empty(), "{path}");
        if safety.level != *expected {
            wrong.push(format!("{path}: {:?}, not {expected:?} ({})", safety.level, safety.reason));
        }
    }
    assert!(wrong.is_empty(), "{system:?}\n{}", wrong.join("\n"));
}

fn running(name: &str, id: &str, path: &str) -> Inventory {
    Inventory {
        running: vec![RunningApp { name: name.into(), id: id.into(), pid: 1, path: path.into() }],
        installed: Vec::new(),
    }
}

fn installed(name: &str, id: &str) -> Inventory {
    Inventory { running: Vec::new(), installed: vec![InstalledApp { name: name.into(), id: id.into() }] }
}

#[test]
fn mac_personal_and_system_data_is_protected() {
    let nobody = Inventory::default();
    check(
        System::Mac,
        &nobody,
        &[
            ("/", Blocked),
            ("~", Blocked),
            ("/Users", Blocked),
            ("/Applications/Safari.app", Blocked),
            ("/System/Library", Blocked),
            ("/usr/local/Homebrew", Blocked),
            ("/Library/Audio/Plug-Ins", Blocked),
            ("/Library/Application Support/SomethingElse", Blocked),
            ("/Library/Developer/CoreSimulator/Volumes/iOS_22A", Blocked),
            ("~/projects/../Documents", Blocked),
            ("relative", Blocked),
            ("~/Documents", Blocked),
            ("~/Library", Blocked),
            ("~/Desktop", Blocked),
            ("~/Pictures", Blocked),
            ("~/projects", Blocked),
            ("~/.config", Blocked),
            ("~/.zshrc", Blocked),
            ("~/.gitconfig", Blocked),
            ("~/.ssh/id_ed25519", Blocked),
            ("~/.gnupg", Blocked),
            ("~/.aws/credentials", Blocked),
            ("~/.kube", Blocked),
            ("~/projects/app/.git", Blocked),
            ("~/projects/app/.jj/repo", Blocked),
            ("~/Library/Preferences/com.apple.finder.plist", Blocked),
            ("~/Library/Keychains/login.keychain-db", Blocked),
            ("~/Library/Mail/V10", Blocked),
            ("~/Pictures/Photos Library.photoslibrary/originals", Blocked),
            ("~/Library/Group Containers/group.com.apple.notes/data", Blocked),
            ("~/Library/Application Support/SomethingNobodyKnows", Blocked),
            ("/Users/Shared/Family.photoslibrary/originals", Blocked),
            ("/Users/Shared/Family.photoslibrary", Caution),
            ("~/Movies/Trip.fcpbundle", Caution),
            ("~/Movies/Trip.fcpbundle/Contents/data", Blocked),
            ("/Library/Application Support/GarageBand", Caution),
            ("/Library/Application Support/Logic/Alchemy", Caution),
            ("/Library/Audio/Apple Loops/Apple/01 Hip Hop", Caution),
        ],
    );
}

#[test]
fn mac_caches_build_output_and_tools() {
    let nobody = Inventory::default();
    check(
        System::Mac,
        &nobody,
        &[
            ("~/file.dmg", Safe),
            ("~/Library/Caches/com.example.editor", Safe),
            ("~/projects/app/node_modules", Safe),
            ("~/.cache/uv", Safe),
            ("~/Library/Developer/Xcode/DerivedData", Safe),
            ("~/Library/Developer/Xcode/Archives", Caution),
            ("~/Library/Developer/Xcode/Archives/2026-09-01/App.xcarchive", Caution),
            ("~/.cache/huggingface", Caution),
            ("~/.cache/huggingface/hub/models--bert", Caution),
            ("~/.m2/repository", Caution),
            ("~/.android/avd", Caution),
            ("~/Library/Android/sdk/system-images", Caution),
            ("~/.ollama/models", Caution),
            ("~/Library/Developer/Xcode/iOS DeviceSupport", Safe),
            ("~/Library/Developer/Xcode/watchOS DeviceSupport/10.0", Safe),
            ("~/Library/Developer/Xcode/UserData/Previews", Safe),
            ("~/.gradle/wrapper/dists", Safe),
            ("~/Library/Developer/Xcode/UserData/CodeSnippets", Blocked),
            ("~/Library/Android/sdk/platforms", Blocked),
            ("~/.m2/settings.xml", Caution),
            ("~/Music/Music/Music Library.musiclibrary", Blocked),
            ("~/Music/Music/Media.localized/Apple Music", Caution),
            ("~/Music/iTunes/Album Artwork/Cache", Safe),
            ("~/Library/Group Containers/243LU875E5.groups.com.apple.podcasts", Blocked),
            ("~/Library/Group Containers/243LU875E5.groups.com.apple.podcasts/Library/Cache", Caution),
            ("~/Library/Caches/com.spotify.client", Safe),
            ("~/Library/HTTPStorages/com.example.app", Caution),
            ("~/Library/Containers/com.example.app/Data/Library/Caches", Safe),
            ("~/Library/Application Support/SomeElectronApp/Code Cache", Safe),
            ("~/Library/Application Support/Google/Chrome/Default/GPUCache", Safe),
            ("~/Library/Application Support/Google/Chrome/Default", Blocked),
            ("~/Library/Application Support/Google/Chrome/OptGuideOnDeviceModel", Caution),
            ("~/Library/Application Support/BraveSoftware/Brave-Browser/Default/Bookmarks", Blocked),
            ("~/Library/Application Support/Firefox/Profiles/abc.default-release/storage/default", Caution),
            ("~/Library/Application Support/Slack/Cache", Safe),
            ("~/Library/Application Support/Slack/storage", Blocked),
            ("~/Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/stable/account-1/postbox/media", Caution),
            (
                "~/Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/stable/account-1/postbox/db/db_sqlite",
                Blocked,
            ),
            ("~/Library/Application Support/MobileSync/Backup/00008110-001A", Caution),
            ("~/Library/Application Support/MobileSync", Blocked),
            ("~/Library/Application Support/MobileSync/Backup/00008110-001A/Manifest.db", Blocked),
            ("~/Library/Messages/Attachments", Blocked),
            ("~/Pictures/Photos Library.photoslibrary", Caution),
            ("~/Pictures/Lightroom/Lightroom Catalog Previews.lrdata", Caution),
            ("~/Pictures/Lightroom/Lightroom Catalog.lrcat", Blocked),
            ("~/Library/Application Support/Code/CachedData", Safe),
            ("~/Library/Application Support/Code/User/workspaceStorage", Caution),
            ("~/Library/Application Support/Code/User/History", Blocked),
            ("~/.pyenv/versions/3.12.1", Caution),
            ("~/.pub-cache/hosted", Safe),
            ("~/Library/Containers/com.docker.docker", Blocked),
            ("~/Library/Containers/com.utmapp.UTM/Data/Documents/Linux.utm/Data/disk.qcow2", Blocked),
            ("~/Parallels/Windows.pvm", Caution),
            ("~/Library/Caches/com.apple.bird", Blocked),
            ("~/Library/Caches/CloudKit", Blocked),
            ("~/Library/Group Containers/UBF8T346G9.OneDriveSyncClientSuite", Blocked),
            ("~/Library/Application Support/Claude/vm_bundles", Caution),
        ],
    );
    let reason =
        |path: &str| rules(System::Mac, Inventory::default(), &[]).assess(&format!("/Users/me/{path}"), true).reason;
    assert!(reason("Library/HTTPStorages/com.example.app").contains("signs you out"));
    assert!(reason("Library/Messages/Attachments").contains("Keep messages"));
    assert!(reason("Movies/Trip.fcpbundle/Render Files").contains("Delete Generated Library Files"));
}

#[test]
fn linux_verdicts() {
    check(
        System::Linux,
        &Inventory::default(),
        &[
            ("/", Blocked),
            ("~", Blocked),
            ("/home", Blocked),
            ("/home/you/x", Blocked),
            ("/etc/passwd", Blocked),
            ("/usr/bin", Blocked),
            ("/boot", Blocked),
            ("/var/lib/docker", Blocked),
            ("/opt/thing", Blocked),
            ("/proc/1", Blocked),
            ("~/Documents", Blocked),
            ("~/Pictures", Blocked),
            ("~/projects", Blocked),
            ("~/.ssh/id_ed25519", Blocked),
            ("~/.gnupg", Blocked),
            ("~/.config", Blocked),
            ("~/.local", Blocked),
            ("~/.local/share", Blocked),
            ("~/.local/share/keyrings", Blocked),
            ("~/.config/SomethingNobodyKnows", Blocked),
            ("~/.local/share/SomethingNobodyKnows", Blocked),
            ("~/.bashrc", Blocked),
            ("~/.config/google-chrome/Default", Blocked),
            ("~/.mozilla/firefox/abc.default", Blocked),
            ("~/projects/app/.git", Blocked),
            ("~/.cache/JetBrains", Caution),
            ("~/.cache/JetBrains/PyCharm2025.1/caches", Safe),
            ("~/.cache/JetBrains/PyCharm2025.1/LocalHistory", Blocked),
            ("~/.cache/Google/AndroidStudio2024.1/index", Safe),
            ("~/.cache/Google/AndroidStudio2024.1/LocalHistory", Blocked),
            ("~/.cache/rclone", Blocked),
            ("~/.cache/rclone/vfs/drive/new.txt", Blocked),
            ("~/.config/hexchat/logs", Caution),
            ("~/.purple/logs", Caution),
            ("~/.local/share/weechat/logs", Caution),
            ("~/.config/google-chrome/Default/GPUCache", Safe),
            ("~/.cache/google-chrome", Safe),
            ("~/.cache/mozilla/firefox", Safe),
            ("~/.cache/uv", Safe),
            ("~/.cache/huggingface", Caution),
            ("~/.ollama/models", Caution),
            ("~/.cache/SomethingNobodyKnows", Safe),
            ("~/projects/app/node_modules", Safe),
            ("~/file.iso", Safe),
            ("~/.config/Code/CachedData", Safe),
            ("~/.config/Code/User/History", Blocked),
            ("~/.var/app/org.example.App/cache", Safe),
            ("~/.var/app/org.example.App/data", Blocked),
            ("~/.claude/projects", Blocked),
            ("~/.claude/projects/-home-me-app", Caution),
            ("~/.claude/settings.json", Blocked),
            ("~/.claude/skills", Blocked),
            ("~/.claude/.credentials.json", Blocked),
            ("~/.codex/sessions", Caution),
            ("~/.codex/archived_sessions", Caution),
            ("~/.codex/auth.json", Blocked),
            ("~/.codex/config.toml", Blocked),
            ("~/.local/share/claude/versions", Blocked),
            ("~/.local/share/claude/versions/2.1.353", Blocked),
            ("~/.local/share/cursor-agent/versions/2025.11.01", Blocked),
            ("~/.config/Claude", Blocked),
            ("~/.config/Claude/vm_bundles", Caution),
            ("~/.config/Claude/vm_bundles/claudevm.bundle/rootfs.img", Blocked),
        ],
    );
}

#[test]
fn windows_verdicts() {
    check(
        System::Windows,
        &Inventory::default(),
        &[
            ("C:/", Blocked),
            ("~", Blocked),
            ("C:/Users", Blocked),
            ("C:/Windows", Blocked),
            ("c:/windows/System32", Blocked),
            ("C:/Program Files/App", Blocked),
            ("C:/ProgramData", Blocked),
            ("C:/$Recycle.Bin", Blocked),
            ("C:/pagefile.sys", Blocked),
            ("~/Documents", Blocked),
            ("~/DOCUMENTS", Blocked),
            ("~/AppData", Blocked),
            ("~/AppData/Local", Blocked),
            ("~/AppData/Roaming", Blocked),
            ("~/.ssh/id_ed25519", Blocked),
            ("~/projects/app/.git", Blocked),
            ("~/projects", Blocked),
            ("~/AppData/Roaming/SomethingNobodyKnows", Blocked),
            ("~/AppData/Local/SomethingNobodyKnows", Blocked),
            ("~/NTUSER.DAT", Blocked),
            ("~/.claude/projects", Blocked),
            ("~/.claude/projects/-home-me-app", Caution),
            ("~/.claude/settings.json", Blocked),
            ("~/.claude/skills", Blocked),
            ("~/.claude/.credentials.json", Blocked),
            ("~/.codex/sessions", Caution),
            ("~/.codex/archived_sessions", Caution),
            ("~/.codex/auth.json", Blocked),
            ("~/.codex/config.toml", Blocked),
            ("~/.local/share/claude/versions/2.1.353", Blocked),
            ("~/AppData/Local/cursor-agent/versions/2025.11.01", Blocked),
            ("~/AppData/Roaming/Claude/vm_bundles", Caution),
            ("~/AppData/Roaming/Claude/vm_bundles/claudevm.bundle/rootfs.vhdx", Blocked),
            ("~/AppData/Local/Packages/Claude_pzs8/LocalCache/Roaming/Claude/vm_bundles", Caution),
            ("~/AppData/Local/Packages/Claude_pzs8/LocalCache/Roaming/Claude", Blocked),
            ("~/AppData/Local/Google/Chrome/User Data/Default", Blocked),
            ("~/AppData/Local/Google/Chrome/User Data/Default/Cache", Safe),
            ("~/AppData/Local/JetBrains/PyCharm2025.1/LocalHistory", Blocked),
            ("~/AppData/Local/Microsoft/Windows/INetCache/Content.Outlook/A1B2", Blocked),
            ("~/AppData/Local/Microsoft/Office/16.0/OfficeFileCache", Blocked),
            ("~/AppData/Local/Microsoft/OneNote/16.0/cache", Blocked),
            ("~/AppData/Roaming/mIRC/logs", Caution),
            ("~/AppData/Roaming/Code/CachedData", Safe),
            ("~/AppData/Roaming/Code/User/History", Blocked),
            ("~/projects/app/node_modules", Safe),
            ("~/.cache/huggingface", Caution),
            ("~/.ollama/models", Caution),
            ("~/file.iso", Safe),
            ("~/AppData/Local/pip/cache", Safe),
            ("~/AppData/Local/Packages/Some.App_x/LocalState", Blocked),
        ],
    );
}

#[test]
fn open_apps_must_quit_first_and_installed_ones_keep_their_data() {
    let chrome = running("Google Chrome", "com.google.Chrome", "/Applications/Google Chrome.app");
    check(
        System::Mac,
        &chrome,
        &[("~/Library/Caches/Google/Chrome", QuitFirst), ("~/Library/Caches/com.google.Chrome", QuitFirst)],
    );
    let editor = running("Editor", "com.example.editor", "/Applications/Editor.app");
    check(
        System::Mac,
        &editor,
        &[("~/Library/Caches/com.example.editor", QuitFirst), ("~/Library/Caches/com.google.Chrome", Safe)],
    );
    let xcode = running("Xcode", "com.apple.dt.Xcode", "/Applications/Xcode.app");
    check(
        System::Mac,
        &xcode,
        &[
            ("~/Library/Developer/Xcode/UserData/Previews", QuitFirst),
            ("~/Library/Developer/Xcode/Archives", QuitFirst),
        ],
    );
    // Music doesn't use old copies of its library.
    let music = running("Music", "com.apple.Music", "/System/Applications/Music.app");
    check(
        System::Mac,
        &music,
        &[("~/Library/Caches/com.apple.Music", QuitFirst), ("~/Music/iTunes/Previous iTunes Libraries", Safe)],
    );
    check(
        System::Mac,
        &installed("Google Chrome", "com.google.Chrome"),
        &[
            ("~/Library/Application Support/Google/Chrome", Blocked),
            ("~/Library/Application Support/Google/Chrome/Default/Cache", Safe),
        ],
    );
    // Its id is dev.kdrag0n.MacVirt; its data is in "….dev.orbstack".
    check(
        System::Mac,
        &installed("OrbStack", "dev.kdrag0n.MacVirt"),
        &[("~/Library/Group Containers/HUAQ24HBR6.dev.orbstack/data", Blocked)],
    );
    check(
        System::Linux,
        &running("chrome", "google-chrome", "/opt/google/chrome/chrome"),
        &[
            ("~/.cache/google-chrome", QuitFirst),
            ("~/.config/google-chrome/Default/GPUCache", QuitFirst),
            ("~/.cache/uv", Safe),
        ],
    );
    check(
        System::Windows,
        &running("chrome", "chrome.exe", "C:/Program Files/Google/Chrome/Application/chrome.exe"),
        &[("~/AppData/Local/Google/Chrome/User Data/Default/Cache", QuitFirst)],
    );
}

#[test]
fn folders_protected_in_settings_beat_every_rule() {
    for system in [System::Mac, System::Linux, System::Windows] {
        let rules = rules(system, Inventory::default(), &["/projects/keep", "/.cache/uv", "/work/app/data"]);
        let level = |path: &str| rules.assess(&format!("{}{path}", home(system)), true).level;
        for path in
            ["/projects/keep", "/projects/keep/node_modules", "/projects/keep/a/b/c.bin", "/.cache/uv", "/work/app"]
        {
            assert_eq!(level(path), Blocked, "{system:?} {path}");
        }
        // Whole names only.
        for path in ["/projects/keep2/node_modules", "/projects/kee", "/projects/other/node_modules"] {
            assert_eq!(level(path), Safe, "{system:?} {path}");
        }
        assert_eq!(
            rules.assess(&format!("{}/projects/keep", home(system)), true).reason,
            "You protected this folder in Settings."
        );
    }
    let windows = rules(System::Windows, Inventory::default(), &["/projects/Keep"]);
    assert_eq!(windows.assess("c:/users/me/PROJECTS/keep/node_modules", true).level, Blocked);
}

#[test]
fn library_bundles_are_all_or_nothing() {
    let rules = rules(System::Mac, Inventory::default(), &[]);
    for kind in [
        "photoslibrary",
        "photolibrary",
        "aplibrary",
        "musiclibrary",
        "tvlibrary",
        "fcpbundle",
        "imovielibrary",
        "logicx",
        "band",
        "photoboothlibrary",
    ] {
        let bundle = format!("/Users/me/Movies/Mine.{kind}");
        assert_eq!(rules.assess(&bundle, true).level, Caution, "{kind}");
        assert_eq!(rules.assess(&format!("{bundle}/Contents/data"), true).level, Blocked, "{kind}");
    }
    let inside = library_bundle("/Users/me/Movies/Trip.fcpbundle/a/b").unwrap();
    assert_eq!((inside.path.as_str(), inside.is_inside), ("/Users/me/Movies/Trip.fcpbundle", true));
    assert!(library_bundle("/Users/me/Music/Song.BAND").is_some_and(|b| !b.is_inside));
    assert!(library_bundle("/Users/me/Music/Bands").is_none());
}

#[test]
fn repositories_and_links_are_judged_by_what_they_are() {
    let dir = tempfile::tempdir().unwrap();
    let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
    let rules = Rules::new(System::CURRENT, &root, Inventory::default(), &[]);
    let repo = format!("{root}/code/repo");
    std::fs::create_dir_all(paths::native(&format!("{repo}/.git"))).unwrap();
    assert_eq!(rules.assess(&repo, true).level, Caution);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc", format!("{root}/code/alias")).unwrap();
        assert_eq!(rules.assess(&format!("{root}/code/alias/x"), true).level, Blocked);
        std::os::unix::fs::symlink(&root, format!("{root}/code/up")).unwrap();
        assert_eq!(rules.assess(&format!("{root}/code/up/.ssh/key"), true).level, Blocked);
    }
}

#[test]
fn a_command_keeps_the_version_it_starts() {
    let dir = tempfile::tempdir().unwrap();
    let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
    let versions = format!("{root}/.local/share/claude/versions");
    std::fs::create_dir_all(paths::native(&versions)).unwrap();
    std::fs::create_dir_all(paths::native(&format!("{root}/.local/bin"))).unwrap();
    for version in ["2.1.9", "2.1.10", "2.1.11"] {
        std::fs::write(paths::native(&format!("{versions}/{version}")), "x").unwrap();
    }
    let rules = Rules::new(System::CURRENT, &root, Inventory::default(), &[]);
    let level = |version: &str| rules.assess(&format!("{versions}/{version}"), false).level;
    assert_eq!((level("2.1.9"), level("2.1.10"), level("2.1.11")), (Safe, Safe, Blocked));
    #[cfg(unix)]
    {
        // Someone went back to it.
        std::os::unix::fs::symlink(format!("{versions}/2.1.10"), format!("{root}/.local/bin/claude")).unwrap();
        assert_eq!((level("2.1.9"), level("2.1.10"), level("2.1.11")), (Safe, Blocked, Blocked));
    }
}

#[test]
fn only_older_versions_go() {
    let siblings: Vec<String> =
        ["PyCharm2023.3", "PyCharm2024.2", "PyCharmCE2024.1", "IntelliJIdea2024.1", "consentOptions"]
            .map(String::from)
            .into();
    let newer = |name: &str| versions::newer(name, &siblings);
    assert_eq!(newer("PyCharm2023.3"), Some("PyCharm2024.2"));
    assert_eq!((newer("PyCharm2024.2"), newer("PyCharmCE2024.1"), newer("consentOptions")), (None, None, None));

    let dir = tempfile::tempdir().unwrap();
    let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
    let rules = Rules::new(System::CURRENT, &root, Inventory::default(), &[]);
    let folder = match System::CURRENT {
        System::Mac => format!("{root}/Library/Application Support/JetBrains"),
        System::Linux => format!("{root}/.config/JetBrains"),
        System::Windows => format!("{root}/AppData/Roaming/JetBrains"),
    };
    for name in ["PyCharm2023.3", "PyCharm2024.2"] {
        std::fs::create_dir_all(paths::native(&format!("{folder}/{name}/options"))).unwrap();
    }
    for (path, level) in [
        ("PyCharm2023.3", Safe),
        ("PyCharm2023.3/options", Safe),
        ("PyCharm2024.2", Blocked),
        ("PyCharm2024.2/options", Blocked),
    ] {
        assert_eq!(rules.assess(&format!("{folder}/{path}"), true).level, level, "{path}");
    }
}

#[test]
fn drives_have_rules_of_their_own() {
    let drive = |change: fn(&mut DriveFacts)| {
        let mut facts = DriveFacts {
            mount: "/Volumes/Archive".into(),
            name: "Archive".into(),
            is_connected: true,
            is_read_only: false,
            is_local: true,
            is_backup: false,
            holds_system: None,
        };
        change(&mut facts);
        let mut rules = rules(System::Mac, Inventory::default(), &[]);
        rules.drives = Box::new(move |path| path.starts_with("/Volumes/Archive").then(|| facts.clone()));
        rules
    };
    let level = |rules: &Rules, path: &str| rules.assess(path, true).level;
    let plain = drive(|_| {});
    for (path, expected) in [
        ("", Blocked),
        ("/.Trashes", Blocked),
        ("/.Spotlight-V100", Blocked),
        ("/Old.photoslibrary/originals", Blocked),
        ("/Old.musiclibrary", Caution),
        ("/code/app/.git", Blocked),
    ] {
        assert_eq!(level(&plain, &format!("/Volumes/Archive{path}")), expected, "{path}");
    }
    assert_ne!(level(&plain, "/Volumes/Archive/videos"), Blocked);
    let refusing: [fn(&mut DriveFacts); 5] = [
        |d| d.is_connected = false,
        |d| d.is_read_only = true,
        |d| d.is_local = false,
        |d| d.is_backup = true,
        |d| d.holds_system = Some("macOS"),
    ];
    for change in refusing {
        assert_eq!(level(&drive(change), "/Volumes/Archive/videos"), Blocked);
    }
}

#[test]
fn tool_commands() {
    assert_eq!(Rules::command(crate::catalog::DOCKER_PRUNE).level, Caution);
    assert!(!crate::catalog::DOCKER_PRUNE.contains("--volumes"));
    assert_eq!(Rules::command("npm cache clean --force").level, Safe);
    assert_eq!(Rules::command("ollama rm llama3").level, Caution);
}

/// On a Mac an .iso or .msi was kept for something else.
#[test]
fn installers_are_each_systems_own() {
    let nobody = Inventory::default();
    let mac = |name: &str| format!("/Users/me/Documents/{name}");
    for (name, level) in
        [("a.dmg", Level::Safe), ("a.XIP", Level::Safe), ("a.iso", Level::Caution), ("a.msi", Level::Caution)]
    {
        assert_eq!(rules(System::Mac, nobody.clone(), &[]).assess(&mac(name), false).level, level, "{name}");
    }
    check(System::Linux, &nobody, &[("/home/me/Documents/a.iso", Level::Safe)]);
}

#[test]
fn a_virtual_machines_files_wait_for_its_app() {
    let docker = running("Docker", "com.docker.docker", "/Applications/Docker.app");
    for path in
        ["VMs/Docker.raw", "VMs/a.vmem", "VMs/a.hds", "VMs/Pixel.avd/data", "old/.lima/default/disk", "VMs/a.vmsn"]
    {
        let path = format!("/Users/me/{path}");
        let open = rules(System::Mac, docker.clone(), &[]).assess(&path, false);
        assert_eq!(open.level, Level::QuitFirst, "{path}: {}", open.reason);
        assert!(!rules(System::Mac, Inventory::default(), &[]).assess(&path, false).stops(), "{path}");
    }
}

/// Taking a file out of an app breaks it, wherever the app is.
#[test]
fn files_inside_an_app_stay() {
    let dir = tempfile::tempdir().unwrap();
    let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
    let make = |path: &str| {
        let path = format!("{root}/{path}");
        std::fs::create_dir_all(paths::native(&path)).unwrap();
        path
    };
    let resources = make("Applications/Foo.app/Contents/Resources");
    let project = make("work/site.app/node_modules");
    make("work/site.app/src");
    std::fs::write(paths::native(&format!("{root}/work/site.app/package.json")), "{}").unwrap();
    let rules = Rules::new(System::CURRENT, &root, Inventory::default(), &[]);
    assert_eq!(rules.assess(&format!("{resources}/x.bin"), false).level, Blocked);
    assert_eq!(rules.assess(&resources, true).level, Blocked);
    assert_eq!(rules.assess(&format!("{root}/Applications/Foo.app"), true).level, Caution);
    assert_eq!(rules.assess(&project, true).level, Safe, "a project with that name");
}

#[test]
fn agents_data_needs_a_look_and_the_rest_of_it_stays() {
    for system in [System::Linux, System::Windows] {
        let support = if system == System::Linux { "~/.config" } else { "~/AppData/Roaming" };
        let machines = format!("{support}/Claude/vm_bundles");
        let inside = format!("{machines}/rootfs.img");
        let more = ["scratch-workspaces", "claude-code-sessions", "claude-code-fixed"];
        let more = more.map(|folder| format!("{support}/Claude/{folder}"));
        check(
            system,
            &Inventory::default(),
            &[
                ("~/.claude/projects/-home-me-app", Caution),
                ("~/.claude/projects", Blocked),
                ("~/.claude/settings.json", Blocked),
                ("~/.codex/sessions", Caution),
                ("~/.codex/archived_sessions", Caution),
                ("~/.codex/auth.json", Blocked),
                ("~/.codex", Blocked),
                ("~/.codex/packages", Caution),
                (&more[0], Caution),
                (&more[1], Caution),
                (&more[2], Caution),
                (&format!("{support}/Claude/claude_desktop_config.json"), Blocked),
                (&machines, Caution),
                (&inside, Blocked),
                // Nothing newer beside them.
                ("~/.local/share/claude/versions/2.1.350", Blocked),
                ("~/.local/share/cursor-agent/versions/2025.10.01", Blocked),
            ],
        );
    }
    check(
        System::Windows,
        &Inventory::default(),
        &[
            ("~/AppData/Local/Google/AndroidStudio2024.1/index", Safe),
            ("~/AppData/Local/Google/AndroidStudio2024.1/LocalHistory", Blocked),
        ],
    );
    check(
        System::Windows,
        &running("studio64", "studio64", "C:/Program Files/Android/Android Studio/bin/studio64.exe"),
        &[("~/AppData/Local/Google/AndroidStudio2024.1/index", QuitFirst)],
    );
}

#[test]
fn an_agents_older_version_goes_unless_it_runs() {
    let dir = tempfile::tempdir().unwrap();
    let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
    let versions = format!("{root}/.local/share/claude/versions");
    std::fs::create_dir_all(paths::native(&versions)).unwrap();
    for name in ["2.1.350", "2.1.353"] {
        std::fs::write(paths::native(&format!("{versions}/{name}")), "x").unwrap();
    }
    let level = |name: &str, apps: Inventory| {
        Rules::new(System::CURRENT, &root, apps, &[]).assess(&format!("{versions}/{name}"), false).level
    };
    assert_eq!(level("2.1.350", Inventory::default()), Safe);
    assert_eq!(level("2.1.353", Inventory::default()), Blocked);
    assert_eq!(level("2.1.350", running("claude", "claude", &format!("{versions}/2.1.350"))), QuitFirst);
    assert_eq!(level("2.1.350", running("claude", "claude", &format!("{versions}/2.1.353"))), Safe);
}

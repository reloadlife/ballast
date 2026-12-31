use super::*;

/// A Homebrew prefix laid out the way brew leaves it on disk.
struct Prefix {
    _dir: tempfile::TempDir,
    path: String,
}

impl Prefix {
    fn empty() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
        Self { _dir: dir, path: root }
    }

    fn new() -> Self {
        let prefix = Self::empty();
        // Two versions, and which is linked from opt/ is up to the test.
        prefix.write(
            "Cellar/node/20.1.0/INSTALL_RECEIPT.json",
            r#"{"installed_on_request":true,"time":100,"source":{"tap":"homebrew/core"},"runtime_dependencies":[{"full_name":"icu4c"},{"bad":1}]}"#,
        );
        prefix.write(
            "Cellar/node/21.0.0/INSTALL_RECEIPT.json",
            r#"{"installed_on_request":true,"time":200,"source":{"tap":"homebrew/core"},"runtime_dependencies":[{"full_name":"icu4c"}]}"#,
        );
        // A dependency node still needs, and one nothing needs any more.
        for (name, version) in [("icu4c", "74.2"), ("libleft", "1.0")] {
            prefix.write(
                &format!("Cellar/{name}/{version}/INSTALL_RECEIPT.json"),
                r#"{"installed_on_request":false,"time":50,"source":{"tap":"homebrew/core"}}"#,
            );
        }
        // From a third-party tap, and pinned.
        prefix.write(
            "Cellar/same/2.0/INSTALL_RECEIPT.json",
            r#"{"installed_on_request":true,"time":70,"source":{"tap":"team/tools"}}"#,
        );
        prefix.write("var/homebrew/pinned/same", "");
        // A receipt brew half wrote: still listed, never called an orphan.
        prefix.write("Cellar/broken/1.0/INSTALL_RECEIPT.json", "{not json");
        // A cask with metadata from two installs, and a folder of its app.
        for (version, stamp) in [("120.0", "20240101000000.000"), ("121.0", "20240201000000.000")] {
            prefix.write(
                &format!("Caskroom/firefox/.metadata/{version}/{stamp}/Casks/firefox.json"),
                r#"{"desc":"Web browser"}"#,
            );
        }
        prefix.folder("Caskroom/firefox/121.0");
        // An empty folder isn't a package.
        prefix.folder("Cellar/empty");
        prefix
    }

    fn write(&self, path: &str, text: &str) {
        let path = join(&self.path, path);
        std::fs::create_dir_all(paths::native(paths::parent(&path).unwrap())).unwrap();
        std::fs::write(paths::native(&path), text).unwrap();
    }

    fn folder(&self, path: &str) {
        std::fs::create_dir_all(paths::native(&join(&self.path, path))).unwrap();
    }

    fn packages(&self) -> HashMap<String, Package> {
        inventory(&self.path).into_iter().map(|p| (p.id(), p)).collect()
    }
}

fn formula(name: &str, installed: &str) -> Package {
    Package::new(name, Kind::Formula, installed)
}

#[test]
fn inventory_comes_from_receipts_without_brew() {
    let prefix = Prefix::new();
    let packages = prefix.packages();
    let mut ids: Vec<&str> = packages.keys().map(String::as_str).collect();
    ids.sort();
    assert_eq!(
        ids,
        [
            "cask:firefox",
            "formula:broken",
            "formula:icu4c",
            "formula:libleft",
            "formula:node",
            "formula:team/tools/same"
        ]
    );
    let node = &packages["formula:node"];
    assert_eq!((node.installed.as_str(), &node.old_versions), ("21.0.0", &vec!["20.1.0".to_owned()]));
    assert_eq!(node.dependencies, ["icu4c"]);
    assert!(!node.orphaned && !packages["formula:icu4c"].orphaned && packages["formula:libleft"].orphaned);
    let same = &packages["formula:team/tools/same"];
    assert!(same.pinned && same.token() == "same");
    let broken = &packages["formula:broken"];
    assert!(broken.installed == "1.0" && !broken.orphaned);
    let firefox = &packages["cask:firefox"];
    assert_eq!((firefox.installed.as_str(), firefox.description.as_str()), ("121.0", "Web browser"));
    assert_eq!(package("gone", Kind::Formula, &prefix.path), None);

    let all: Vec<Package> = packages.into_values().collect();
    let leaves = leaves(&all);
    assert!(leaves.contains("formula:node") && leaves.contains("formula:libleft") && !leaves.contains("formula:icu4c"));
}

#[cfg(unix)]
#[test]
fn the_linked_version_is_the_one_in_use() {
    let prefix = Prefix::new();
    prefix.folder("opt");
    std::os::unix::fs::symlink("../Cellar/node/20.1.0", join(&prefix.path, "opt/node")).unwrap();
    let node = package("node", Kind::Formula, &prefix.path).unwrap();
    assert_eq!((node.installed.as_str(), &node.old_versions), ("20.1.0", &vec!["21.0.0".to_owned()]));
}

#[cfg(unix)]
#[test]
fn cask_apps_are_found_where_they_were_moved_and_once() {
    let prefix = Prefix::empty();
    prefix.folder("custom-apps/Example.app");
    let app = join(&prefix.path, "custom-apps/Example.app");
    for version in ["1", "2"] {
        prefix.folder(&format!("Caskroom/example/{version}"));
        let folder = join(&prefix.path, &format!("Caskroom/example/{version}"));
        std::os::unix::fs::symlink(&app, join(&folder, "Example.app")).unwrap();
        std::os::unix::fs::symlink(join(&prefix.path, "missing"), join(&folder, "Missing.app")).unwrap();
    }
    assert_eq!(linked_apps(&join(&prefix.path, "Caskroom/example")), [paths::canonical(&app)]);
}

#[test]
fn the_fingerprint_changes_when_a_package_does() {
    let prefix = Prefix::new();
    let before = fingerprint(&prefix.path);
    assert_eq!(before, fingerprint(&prefix.path));
    prefix.folder("Cellar/wget/1.24");
    assert_ne!(before, fingerprint(&prefix.path));
}

#[test]
fn the_saved_list_round_trips_and_checks_its_prefix() {
    let prefix = Prefix::new();
    let file = join(&prefix.path, "support/homebrew-inventory.json");
    let mut packages = inventory(&prefix.path);
    (packages[0].bytes, packages[0].last_used) = (Some(1234), Some(1_798_711_200));
    Saved::new(&prefix.path, "abc".into(), packages.clone()).save(&file).unwrap();
    let saved = Saved::load(&prefix.path, &file).unwrap();
    assert_eq!((saved.fingerprint.as_str(), saved.packages), ("abc", packages));
    let text = std::fs::read_to_string(paths::native(&file)).unwrap();
    assert!(text.contains(r#""lastUsed":820404000.0"#) && text.contains(r#""installedOnRequest":true"#), "{text}");
    assert_eq!(Saved::load("/elsewhere", &file), None);
    std::fs::write(paths::native(&file), "garbage").unwrap();
    assert_eq!(Saved::load(&prefix.path, &file), None);
}

#[test]
fn previews_are_read_as_the_app_writes_them_and_forgotten_after_a_cleanup() {
    let prefix = Prefix::empty();
    let file = join(&prefix.path, "homebrew-extras.json");
    prefix.write(
        "homebrew-extras.json",
        r#"{"version":1,"prefix":"/opt/homebrew","date":820404000.5,"orphans":["a"],
            "oldVersions":{"items":[{"path":"/opt/homebrew/Cellar/a/1","bytes":5,"files":2},{"path":"/x"}],"bytes":5},
            "fullCleanup":{"items":[],"bytes":9}}"#,
    );
    let extras = Extras::load("/opt/homebrew", &file).unwrap();
    assert_eq!((extras.date, extras.full_cleanup.unwrap().bytes), (1_798_711_200, 9));
    let (old, downloads) = extras.old_versions.as_ref().unwrap().split("/opt/homebrew");
    assert_eq!((old.len(), downloads.len()), (1, 1));
    forget_previews(&file).unwrap();
    let left = Extras::load("/opt/homebrew", &file).unwrap();
    assert_eq!((left.orphans, left.old_versions, left.full_cleanup), (Some(vec!["a".into()]), None, None));
    assert_eq!(Extras::load("/usr/local", &file), None);
}

#[test]
fn merging_keeps_what_is_known_until_the_version_changes() {
    let mut known = formula("node", "20");
    (known.available, known.outdated) = ("21".into(), true);
    (known.description, known.bytes) = ("JavaScript runtime".into(), Some(100));
    let mut same = formula("git", "2.0");
    (same.available, same.outdated) = ("2.1".into(), true);
    let merged = merge(vec![formula("node", "21"), formula("git", "2.0"), formula("new", "1")], &[known, same]);
    // Upgraded: the old update flag is stale, the description and size aren't.
    assert!(!merged[0].outdated && merged[0].description == "JavaScript runtime" && merged[0].bytes == Some(100));
    assert!(merged[1].outdated && merged[1].available == "2.1");
    assert_eq!(merged[2].name, "new");
}

#[test]
fn reads_brews_own_list() {
    let json = r#"{"formulae":[{"name":"same","full_name":"team/tap/same","desc":"A tool","installed":[{"version":"1"},{"version":"2"}],"versions":{"stable":"3"},"outdated":true,"pinned":true}],"casks":[{"token":"same","full_token":"same","installed":"2","version":"2","desc":null,"outdated":false}]}"#;
    let packages = parse(json.as_bytes()).unwrap();
    let same = packages.iter().find(|p| p.kind == Kind::Formula).unwrap();
    assert_eq!((same.installed.as_str(), same.available.as_str()), ("1, 2", "3"));
    assert!(same.pinned && same.outdated && packages[0].id() != packages[1].id());
    assert_eq!(arguments("upgrade", same), ["upgrade", "--formula", "--", "team/tap/same"]);
    for bad in ["{}", "[]", ""] {
        assert!(parse(bad.as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn one_malformed_entry_does_not_hide_the_rest() {
    let json = r#"{"formulae":[{"name":"good","desc":"Fine","installed":[{"version":"1.0"}],"versions":{"stable":"1.1"},"outdated":true},
        {"desc":"no name"}, {"name":"odd","installed":[{"version":"2"},{"nope":true}]}],
        "casks":[{"token":"app","installed":"3","version":"3"},{"token":42}]}"#;
    let packages = parse(json.as_bytes()).unwrap();
    assert_eq!(packages.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["app", "good", "odd"]);
    assert!(packages[1].outdated && packages[2].installed == "2");
}

#[test]
fn updates_are_read_leniently_and_applied() {
    let json = r#"{"formulae":[{"name":"node","installed_versions":["20"],"current_version":"21","pinned":false},
        {"installed_versions":["1"]}, {"name":"held","current_version":"5","pinned":true}],
        "casks":[{"name":"firefox","current_version":"122.0"}]}"#;
    let updates = parse_outdated(json.as_bytes()).unwrap();
    assert_eq!(updates.len(), 3);
    assert_eq!(updates["formula:node"], Update { available: "21".into(), pinned: false });
    assert_eq!(updates["cask:firefox"].available, "122.0");
    assert!(parse_outdated(b"{}").is_err() && parse_outdated(b"not json").is_err());

    let mut stale = formula("wget", "1");
    (stale.available, stale.outdated) = ("2".into(), true);
    let mut packages = [formula("node", "20"), formula("homebrew/core/held", "4"), stale];
    apply_updates(&updates, &mut packages);
    assert!(packages[0].outdated && packages[0].available == "21");
    assert!(packages[1].outdated && packages[1].pinned);
    assert!(!packages[2].outdated && packages[2].available == "1");
}

#[test]
fn sorting_keeps_unknown_values_last() {
    let package = |name: &str, bytes: Option<i64>, used: Option<i64>| {
        let mut package = formula(name, "1");
        (package.bytes, package.last_used) = (bytes, used);
        package
    };
    let mut packages = [
        package("unknown", None, None),
        package("big", Some(900), Some(200)),
        package("small", Some(10), Some(100)),
        package("zero", Some(0), None),
    ];
    for (order, expected) in [
        (Sort::Size, ["big", "small", "zero", "unknown"]),
        (Sort::OldestUse, ["small", "big", "unknown", "zero"]),
        (Sort::NewestUse, ["big", "small", "unknown", "zero"]),
        (Sort::Name, ["big", "small", "unknown", "zero"]),
    ] {
        sort(&mut packages, order);
        assert_eq!(packages.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), expected, "{order:?}");
    }
}

#[test]
fn changes_that_need_a_password_say_what_to_run() {
    let zoom = Package::new("zoom", Kind::Cask, "1");
    let sudo =
        failure("==> Running installer for zoom\nsudo: a terminal is required to read the password", "upgrade", &zoom);
    assert_eq!(sudo.command.as_deref(), Some("brew upgrade --cask zoom"));
    assert!(sudo.message.contains("Terminal"));
    let plain = failure("Warning: something\n\x1b[31mError\x1b[0m: No available formula", "uninstall", &zoom);
    assert_eq!(plain.command, None);
    assert!(plain.message.ends_with("Error: No available formula"), "{}", plain.message);
}

#[test]
fn reads_brews_dry_runs() {
    let output = "\x1b[34m==>\x1b[0m \x1b[1mWould autoremove 2 unneeded formulae:\x1b[0m\nlibleft\nopenssl@1.1\n";
    assert_eq!(parse_autoremove(output), ["libleft", "openssl@1.1"]);
    let real =
        "==> Autoremoving 1 unneeded formula:\nlibleft\nUninstalling /opt/homebrew/Cellar/libleft/1... (3 files)\nx\n";
    assert_eq!(parse_autoremove(real), ["libleft"]);
    assert!(parse_autoremove("Warning: nothing\n").is_empty());

    let preview = parse_cleanup(
        "Would remove: /c/Cellar/a/1 (1,234 files, 4.2MB)\nWould remove: /c/x (y).tar.gz (640B)\n\
         Would remove (broken link): /c/bin/z\nWould remove: /c/empty\nnoise\n\
         ==> This operation would free approximately 4.3MB of disk space.\n",
    );
    assert_eq!(preview.bytes, 4_300_000);
    let items: Vec<_> = preview.items.iter().map(|i| (i.path.as_str(), i.bytes, i.files)).collect();
    assert_eq!(
        items,
        [
            ("/c/Cellar/a/1", Some(4_200_000), Some(1234)),
            ("/c/x (y).tar.gz", Some(640), None),
            ("/c/bin/z", None, None),
            ("/c/empty", None, None)
        ]
    );
    assert_eq!(parse_cleanup("Would remove: /a (1KB)\nWould remove: /b (2KB)").bytes, 3000);
    assert_eq!((parse_size("2GB"), parse_size("x"), parse_size("-1B")), (Some(2_000_000_000), None, None));
}

#[test]
fn reads_services() {
    let json = r#"[{"name":"postgresql@16","status":"started","user":"me","file":"/x"},{"status":"none"},{"name":"redis","status":"none","user":null}]"#;
    let services = parse_services(json.as_bytes()).unwrap();
    assert_eq!(services.len(), 2);
    assert_eq!((services[0].status.as_str(), services[1].user.as_ref()), ("started", None));
    assert!(parse_services(b"{}").is_err());
}

/// The suggestion, `packages`, `check` and `extras` against a `brew` that
/// prints what the real one does.
#[cfg(unix)]
#[test]
fn asks_brew_only_what_it_must() {
    use std::os::unix::fs::PermissionsExt;
    let prefix = Prefix::new();
    prefix.write(
        "bin/brew",
        "#!/bin/sh\necho \"$*\" >> \"$(dirname \"$0\")/ran\"\ncase \"$1\" in\n\
         outdated) echo '{\"formulae\":[{\"name\":\"node\",\"current_version\":\"22\"}],\"casks\":[]}';;\n\
         services) echo '[]';;\n*) echo 'Error: sudo' >&2; exit 1;;\nesac\n",
    );
    let executable = join(&prefix.path, "bin/brew");
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    let brew = Homebrew { executable, prefix: prefix.path.clone(), cancel: CancelFlag::new() };
    let node = package("node", Kind::Formula, &prefix.path).unwrap();
    assert!(brew.services().unwrap().is_empty());
    assert_eq!(brew.upgrade(&node).unwrap_err().command.as_deref(), Some("brew upgrade --formula node"));
    assert!(brew.extras().unwrap_err().to_string().contains("clean up"));
    let ran = std::fs::read_to_string(join(&prefix.path, "bin/ran")).unwrap();
    assert_eq!(ran, "services list --json\nupgrade --formula -- node\nautoremove --dry-run\n");
}

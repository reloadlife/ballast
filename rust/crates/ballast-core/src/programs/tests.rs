//! Recorded answers of the real tools (dpkg 1.22, apt 2.8, rpm 4.18, pacman
//! 6.0, Flatpak 1.14), about packages made up for it.

use std::collections::HashMap;

use super::registry::{Data, Entry, Registry};
use super::*;

const DAY: i64 = 86_400;

// MARK: Reading answers

#[test]
fn reads_what_dpkg_and_apt_say() {
    let owners = "xterm: /usr/share/applications/debian-xterm.desktop\n\
        diversion by dash from: /bin/sh\n\
        openjdk-21-jre:amd64: /usr/share/applications/openjdk-21-java.desktop\n\
        one, two: /usr/share/applications/shared.desktop\n";
    let packages: Vec<String> = native::parse_dpkg_owners(owners).into_iter().map(|(p, _)| p).collect();
    assert_eq!(packages, ["xterm", "openjdk-21-jre:amd64"]);

    let text = "openjdk-21-jre\tamd64\tinstalled\tno\tno\toptional\tjava\t724\t1797688651\t21.0.13.1+2-1~24.04.1\tinstall\n\
        steam\ti386\tinstalled\tno\tno\toptional\tmultiverse/games\t10\t1797688651\t1\tinstall\n\
        bash\tamd64\tinstalled\tyes\tno\trequired\tshells\t1900\t1797688651\t5.2\thold\n\
        old\tamd64\tconfig-files\tno\tno\toptional\tx11\t10\t1797688651\t1\tinstall\n\
        studio-desktop\tall\tinstalled\tno\tno\toptional\tuniverse/metapackages\t10\t\t1\tinstall\n";
    let known = native::parse_dpkg(text, "amd64");
    let names: Vec<(&str, bool)> = known.iter().map(|p| (p.name.as_str(), p.is_needed)).collect();
    assert_eq!(names, [("openjdk-21-jre", false), ("steam:i386", false), ("bash", true), ("studio-desktop", true)]);
    assert_eq!((known[0].bytes, known[0].installed), (Some(724 << 10), Some(1_797_688_651)));
    assert_eq!(known[3].installed, None);
    assert_eq!(known.iter().filter(|p| p.is_held).map(|p| p.name.as_str()).collect::<Vec<_>>(), ["bash"]);

    let text = "Reading package lists...\nThe following packages will be REMOVED:\n  xterm\n\
        Remv libreoffice-common [4:24.2.7] [libreoffice-core:amd64 libreoffice-draw:amd64 ]\nRemv steam:i386 [1]\n";
    assert_eq!(native::parse_apt(text), Ok(vec!["libreoffice-common".into(), "steam:i386".into()]));
    assert_eq!(native::parse_apt("Remv exim4 [4]\nInst postfix (3 x)\n"), Err("postfix".into()));
    assert_eq!(native::parse_apt("Remv a [1]\nPurg xterm [1]\n"), Ok(Vec::new()), "settings weren't asked about");
}

#[test]
fn reads_what_rpm_and_pacman_say() {
    let text = "P\tballast-app\tballast-app-1.2-3.noarch\t1.2-3\t18\t1798743710\nF\t/usr/bin/ballast-app\n\
        F\t/usr/share/applications/ballast-app.desktop\n\
        P\tballast-app\tballast-app-1.2-3.noarch\t1.2-3\t18\t1798743710\nF\t/usr/bin/ballast-app\n\
        file /usr/share/applications/x.desktop is not owned by any package\n";
    let found = native::parse_rpm(text);
    assert_eq!(found.len(), 1);
    let (package, files) = &found[0];
    assert_eq!((package.target.as_str(), package.bytes, files.len()), ("ballast-app-1.2-3.noarch", Some(18), 2));
    let refused = "error: Failed dependencies:\n\tballast-lib is needed by (installed) ballast-app-1.2-3.noarch\n";
    assert_eq!(native::needed_by(refused), ["ballast-app-1.2-3.noarch"]);

    let owners = "/usr/share/applications/ballast-app.desktop is owned by ballast-app 1.2-3\n\
        error: No package owns /usr/share/applications/none.desktop\n";
    let file = "/usr/share/applications/ballast-app.desktop";
    assert_eq!(native::parse_pacman_owners(owners), [(file.into(), "ballast-app".into(), "1.2-3".into())]);
    let record = "%NAME%\nballast-app\n\n%INSTALLDATE%\n1798743711\n\n%SIZE%\n123456\n\n%DEPENDS%\nballast-lib\n";
    assert_eq!(native::parse_pacman(record), (Some(123_456), Some(1_798_743_711)));
    let refused = "error: failed to prepare transaction (could not satisfy dependencies)\n\
        :: removing ballast-lib breaks dependency 'ballast-lib' required by ballast-app\n";
    assert_eq!(native::needed_by(refused), ["ballast-app"]);
}

#[test]
fn reads_what_flatpak_and_snap_say() {
    let text = "org.example.MadeUp\t\t301.1\u{A0}kB\tuser\torg.example.MadeUp/x86_64/stable\n\
        ../../x.y.z\t\t1\u{A0}kB\tuser\t../../x.y.z/x86_64/stable\n\
        org.example.Other\t\t1\u{A0}kB\tuser\torg.example.MadeUp/x86_64/stable\n";
    let rows = flatpak::parse_list(text);
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].bytes, rows[0].installation.as_str()), (Some(301_100), "user"));

    let text = "\n\n 1.\t   \torg.example.MadeUp\tstable\tr\n 2.\t   \torg.example.MadeUp.Locale\tstable\tr\n\n\
        Proceed with these changes to the user installation? [Y/n]: n\n";
    assert_eq!(flatpak::parse_preview(text).unwrap(), ["org.example.MadeUp", "org.example.MadeUp.Locale"]);
    assert_eq!(flatpak::parse_preview(&text.replace("stable\tr\n 2", "stable\tu\n 2")), None);
    for (id, expected) in
        [("org.gimp.GIMP", true), ("org.x", false), ("org..x", false), ("a/b.c.d", false), ("..", false), ("", false)]
    {
        assert_eq!(is_flatpak_id(id), expected, "{id}");
    }

    let text = "Interface  Plug  Slot  Notes\ncontent  theme-user:themes  themes:themes  -\n\
        content  themes:gnome  gnome-46:gnome  -\nhome  themes:home  :home  -\n";
    assert_eq!(snap::users(text, "themes"), ["theme-user"]);
    assert!(snap::users(text, "theme-user").is_empty());
    let (kind, version) = snap::parse_meta("name: core22\nversion: '2024'\ntype: base\n");
    assert_eq!((kind.as_str(), version.as_str()), ("base", "2024"));
}

#[test]
fn gnomes_record_is_complete_only_for_all_of_a_package() {
    let text = "<?xml version=\"1.0\"?>\n<application-state>\n  <context id=\"\">\n    \
        <application id=\"org.gnome.Maps.desktop\" score=\"3.5\" last-seen=\"1700000000\"/>\n    \
        <application id=\"broken.desktop\" score=\"1\"/>\n  </context>\n</application-state>\n";
    assert_eq!(desktop::parse_seen(text), HashMap::from([("org.gnome.Maps".to_owned(), 1_700_000_000)]));

    let file = "[Desktop Entry]\nType=Application\nName=Foo\nName[de]=Fu\nExec=env A=1 /opt/foo/foo %u\n\
        [Desktop Action new]\nName=New\nExec=x\n";
    let foo = desktop::parse("/x/foo.desktop", file).unwrap();
    assert_eq!((foo.id.as_str(), foo.name.as_str(), foo.program.as_str()), ("foo", "Foo", "foo"));
    for hidden in ["NoDisplay=true", "Hidden=true", "Type=Link"] {
        let file = format!("[Desktop Entry]\nName=Foo\n{hidden}\n");
        assert_eq!(desktop::parse("/x/foo.desktop", &file), None, "{hidden}");
    }
}

#[test]
fn unused_takes_a_record_that_would_know() {
    let now = 1_800_000_000;
    let app = |days: i64, is_complete: bool| {
        let mut app = Program::new(Source::Dpkg, "x");
        app.last_opened = Some(Opened { at: now - days * DAY, from: "", is_complete });
        app
    };
    assert!(app(300, true).is_unused(6, now));
    assert!(!app(10, true).is_unused(6, now) && !app(300, false).is_unused(6, now));
    assert!(!Program::new(Source::Dpkg, "x").is_unused(6, now), "no record says nothing");
    let started = Program { starts_by_itself: true, ..app(300, true) };
    let open = Program { is_open: true, ..app(300, true) };
    assert!(!started.is_unused(6, now) && !open.is_unused(6, now));
}

// MARK: Windows, from a made-up registry

fn entry(key: &str, values: &[(&'static str, &str)]) -> Entry {
    let value = |(name, text): &(&'static str, &str)| {
        let number = text.parse().map(Data::Number).unwrap_or_else(|_| Data::Text((*text).to_owned()));
        (*name, if *name == "InstallDate" { Data::Text((*text).to_owned()) } else { number })
    };
    Entry { scope: "account", key: key.into(), values: values.iter().map(value).collect() }
}

fn folders() -> HashMap<&'static str, String> {
    HashMap::from([
        ("ProgramW6432", r"C:\Program Files".into()),
        ("SystemRoot", r"C:\Windows".into()),
        ("System", r"C:\Windows\System32".into()),
        ("LOCALAPPDATA", r"C:\Users\me\AppData\Local".into()),
        ("UserProgramFiles", r"C:\Users\me\AppData\Local\Programs".into()),
        ("USERPROFILE", r"C:\Users\me".into()),
    ])
}

#[test]
fn an_uninstall_command_is_the_apps_own_program() {
    let there =
        ["C:/Program Files/Foo/unins000.exe", "C:/Program.exe files/Bar/remove.exe", "C:/Windows/System32/cmd.exe"];
    let command = |line: &str| {
        let exists = |path: &str| there.contains(&path);
        let entry = entry("Foo", &[("UninstallString", line)]);
        windows::uninstall_command(&entry, "C:/Windows/System32", &exists)
    };
    let foo = there[0];
    for (line, expected) in [
        (r#""C:\Program Files\Foo\unins000.exe""#, Some(vec![foo])),
        (r#""C:\Program Files\Foo\unins000.exe" /x "a b""#, Some(vec![foo, r#"/x "a b""#])),
        (r"C:\Program Files\Foo\unins000.exe --uninstall", Some(vec![foo, "--uninstall"])),
        (r"C:\Program.exe files\Bar\remove.exe", Some(vec![there[1]])),
        (r#""C:\Program Files\Foo\gone.exe""#, None),
        (r#""unins000.exe""#, None),
        (r#""C:\Windows\System32\cmd.exe" /c del x"#, None),
        (r"rundll32.exe dfshim.dll,ShArpMaintain x", None),
        ("", None),
        (
            "MsiExec.exe /I{23170F69-40C1-2702-2408-000001000000}",
            Some(vec!["C:/Windows/System32/msiexec.exe", "/X{23170F69-40C1-2702-2408-000001000000}"]),
        ),
        ("MsiExec.exe /I nothing", None),
        (
            r#"msiexec /qb /uninstall "{23170F69-40C1-2702-2408-000001000000}""#,
            Some(vec!["C:/Windows/System32/msiexec.exe", "/X{23170F69-40C1-2702-2408-000001000000}"]),
        ),
        (
            r#"MsiExec.exe/X{23170F69-40C1-2702-2408-000001000000} /l "{23170F69-40C1-2702-2408-000001000000}.log""#,
            Some(vec!["C:/Windows/System32/msiexec.exe", "/X{23170F69-40C1-2702-2408-000001000000}"]),
        ),
        // Patches, which name the product that stays.
        (
            "msiexec.exe /package {23170F69-40C1-2702-2408-000001000000} /uninstall {11111111-2222-3333-4444-555555555555} /qb+",
            None,
        ),
        ("msiexec /I{23170F69-40C1-2702-2408-000001000000} MSIPATCHREMOVE=C:\\x.msp", None),
        (r"msiexec /p C:\x.msp REINSTALL=ALL {23170F69-40C1-2702-2408-000001000000}", None),
        ("msiexec /l*v {23170F69-40C1-2702-2408-000001000000}", None),
    ] {
        let expected = expected.map(|e| e.into_iter().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(command(line), expected, "{line}");
    }
    // By its key, when that's a product's and not one of its patches'.
    let by_key = |key: &str| {
        let entry = entry(key, &[("WindowsInstaller", "1"), ("UninstallString", "")]);
        windows::uninstall_command(&entry, "C:/Windows/System32", &|_| false).map(|c| c[1].clone())
    };
    let code = "{23170F69-40C1-2702-2408-000001000000}";
    assert_eq!((by_key(code), by_key(&format!("{code}.KB1"))), (Some(format!("/X{code}")), None));
}

#[test]
fn a_manifest_names_what_the_start_menu_shows() {
    let text = "<Package><Properties><Framework>false</Framework></Properties><Applications>\
        <Application Id=\"App\"><uap:VisualElements\r\n  DisplayName=\"ms-resource:AppName\" Description=\"x\">\
        </uap:VisualElements></Application>\
        <Application Id=\"B\"><uap:VisualElements DisplayName=\"Cut &amp; Paste\" AppListEntry=\"default\"/></Application>\
        <Application Id=\"C\"><uap:VisualElements DisplayName=\"Hidden\" AppListEntry=\"none\"/></Application>";
    assert_eq!(windows::manifest_apps(text), ["ms-resource:AppName", "Cut & Paste"]);
    assert!(windows::manifest_apps(&text.replace("false</Framework", "true</Framework")).is_empty());
}

#[test]
fn a_shared_folder_is_no_apps_own() {
    let registry = Registry { folders: folders(), ..Registry::default() };
    for (folder, expected) in [
        (r"C:\Program Files\Foo\", true),
        (r#""C:\Users\me\AppData\Local\Programs\Foo""#, true),
        (r"C:\Program Files", false),
        (r"C:\Program Files\Common Files\Foo", false),
        (r"C:\Users\me", false),
        (r"C:\Users", false),
        (r"C:\", false),
        (r"C:\Windows\System32", false),
        ("", false),
    ] {
        assert_eq!(windows::own_folder(folder, &registry).is_some(), expected, "{folder}");
    }
}

#[test]
fn explorers_record_is_an_apps_own_or_only_moves_its_date() {
    let steps = |unix: i64| ((unix + 11_644_473_600) as u64 * 10_000_000).to_le_bytes();
    let mut data = [0u8; 72];
    data[60..68].copy_from_slice(&steps(1_700_000_000));
    let name = r"{6Q809377-6NS0-444O-8957-N3773S02200R}\Zbmvyyn Sversbk\sversbk.rkr";
    let decoded = windows::decode_opened(name, &data).unwrap();
    assert_eq!(decoded.0, r"{6D809377-6AF0-444B-8957-A3773F02200E}\Mozilla Firefox\firefox.exe");
    assert_eq!(decoded.1, 1_700_000_000);
    assert_eq!(windows::decode_opened("HRZR_PGYFRFFVBA", &[0; 72]), None);
    assert_eq!(windows::decode_opened("x", &[0; 16]), None);

    let registry = Registry {
        opened: vec![
            decoded,
            ("308046B0AF4A39CB".into(), 1_720_000_000),
            (r"{A77F5D77-2E2B-44C3-A6A2-ABA601054A51}\Git GUI.lnk".into(), 1_710_000_000),
            ("Microsoft.Notes_8wekyb3d8bbwe!App".into(), 1_730_000_000),
        ],
        folders: folders(),
        ..Registry::default()
    };
    let started = windows::Started::new(&registry, &["Mozilla Firefox (x64 en-US)", "Git GUI 2.44"]);
    let at = |name: &str, folder: &str| started.desktop_app(name, folder).map(|o| o.at);
    // Something was started since under an identifier that says nothing: it
    // may well have been this.
    let firefox = started.desktop_app("Mozilla Firefox (x64 en-US)", "C:/Program Files/Mozilla Firefox").unwrap();
    assert_eq!((firefox.at, firefox.is_complete), (1_700_000_000, false));
    assert_eq!(at("Git GUI 2.44", ""), Some(1_710_000_000));
    assert_eq!(at("Git Extras", "C:/Program Files/Git Extras"), None, "another app's record isn't its own");
    assert_eq!(started.packaged_app("Microsoft.Notes_8wekyb3d8bbwe").map(|o| o.at), Some(1_730_000_000));
    assert_eq!(started.packaged_app("Microsoft.Note_8wekyb3d8bbwe"), None);
    assert_eq!(windows::plain_name("7-Zip 24.08 (x64)"), "7-zip");
    assert_eq!(
        windows::family_of("Microsoft.Notes_1.0.0.0_x64__8wekyb3d8bbwe").as_deref(),
        Some("Microsoft.Notes_8wekyb3d8bbwe")
    );
    assert!(!is_family("..") && !is_family("../a_8wekyb3d8bbwe") && !is_family("Microsoft.Notes"));
}

// MARK: Whole runs, with programs that stand in for the real ones

#[cfg(unix)]
mod runs {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::safety::Rules;

    struct Computer {
        _dir: tempfile::TempDir,
        root: String,
    }

    /// Nothing of anyone's: a system process, whose path can't be read.
    fn nothing_open() -> Vec<RunningApp> {
        vec![RunningApp { name: "made-upd".into(), id: "made-upd".into(), pid: 7, path: String::new() }]
    }

    const SNAP: &str = "[Desktop Entry]\nType=Application\nName=Snappy\nExec=x\nX-SnapInstanceName=snappy\n";

    thread_local!(static OPEN_IN: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) });

    impl Computer {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = paths::canonical(dir.path().to_str().unwrap());
            Self { _dir: dir, root }
        }

        fn write(&self, path: &str, text: &str) -> String {
            let path = format!("{}{path}", self.root);
            std::fs::create_dir_all(paths::parent(&path).unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }

        fn app(&self, id: &str, name: &str) -> String {
            let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/usr/bin/{id}\n");
            self.write(&format!("/usr/share/applications/{id}.desktop"), &text)
        }

        /// A shell script. Each notes how it was called in "calls".
        fn tool(&self, name: &str, script: &str) {
            let root = &self.root;
            let text = format!(
                "#!/bin/sh\nR='{root}' PATH=/usr/bin:/bin\nprintf '%s\\n' \"{name} $*\" >> \"$R/calls\"\n{script}\n"
            );
            let path = self.write(&format!("/tools/{name}"), &text);
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn calls(&self) -> String {
            let calls = std::fs::read_to_string(format!("{}/calls", self.root)).unwrap_or_default();
            let _ = std::fs::remove_file(format!("{}/calls", self.root));
            calls.replace(&self.root, "")
        }

        fn programs(&self, is_root: bool) -> Programs {
            let tools = format!("{}/tools", self.root);
            Programs {
                system: System::Linux,
                home: format!("{}/home", self.root),
                root: self.root.clone(),
                path: tools.clone(),
                system_path: tools,
                is_root,
                registry: registry::read,
                open: nothing_open,
            }
        }

        fn rules(&self) -> Rules<'static> {
            Rules::new(System::Linux, &format!("{}/home", self.root), Inventory::default(), &[])
        }
    }

    /// Xterm, and a small office whose parts need each other.
    fn debian() -> Computer {
        let computer = Computer::new();
        computer.write("/var/lib/dpkg/status", "");
        computer.app("xterm", "XTerm");
        computer.app("uxterm", "UXTerm");
        computer.app("office", "Office");
        computer.app("writer", "Writer");
        computer.app("handmade", "Nobody's");
        computer.app("shell", "Shell");
        computer.write("/usr/share/xsessions/made-up.desktop", "");
        // Like the real one, it goes on when another package needs one.
        computer.tool(
            "dpkg",
            r#"case "$1" in
--print-architecture) echo amd64;;
--log=/dev/null) [ "$2" = --simulate ] || exit 9; [ -e "$R/held-back" ] && { echo "no such thing" >&2; exit 1; }; true;;
--remove) shift; status=0
  for p in "$@"; do
    if [ $p = office ] && [ -e "$R/late" ]; then echo "late depends on office." >&2; status=1; else touch "$R/gone-$p"; fi
  done; exit $status;;
esac"#,
        );
        computer.tool(
            "dpkg-query",
            r#"case "$1" in
-S) for p in xterm:uxterm xterm:xterm office:office office-writer:writer made-shell:shell; do
      echo "${p%%:*}: $R/usr/share/applications/${p##*:}.desktop"; done
    echo "made-shell: $R/usr/share/xsessions/made-up.desktop"; exit 1;;
-L) shift; for p in "$@"; do echo "/usr/bin/$p"; echo; [ $p = made-shell ] && echo /usr/share/xsessions/made-up.desktop; done; true;;
*)  form="$2"; shift 2
    if [ "$form" = '-f=${db:Status-Status}' ]; then [ -e "$R/gone-$1" ] && exit 1; printf installed; exit 0; fi
    for p in "$@"; do e=no; [ $p = core ] && e=yes
      w=install; [ -e "$R/hold-$p" ] && w=hold
      printf '%s\tamd64\tinstalled\t%s\tno\toptional\tx11\t2445\t1797688651\t1.0\t%s\n' $p $e $w; done;;
esac"#,
        );
        computer.tool(
            "apt-get",
            r#"[ "$1" = -s ] && [ "$2" = --no-purge ] || exit 9
case "$5" in
    office) echo "Remv office-writer [1]"; echo "Remv office [1]"; [ -e "$R/worse" ] && echo "Remv core [1]"; true;;
    *) echo "Remv $5 [1]";;
esac"#,
        );
        computer.tool("pkexec", r#"[ -e "$R/refuse" ] && exit 126; exec "$@""#);
        computer
    }

    fn named(listing: &Listing, name: &str) -> Program {
        listing.programs.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("{name}: {listing:?}")).clone()
    }

    #[test]
    fn lists_debians_apps_with_three_questions() {
        let computer = debian();
        let now = unix_now();
        let seen = format!(
            "<application id=\"xterm.desktop\" last-seen=\"{0}\"/><application id=\"office.desktop\" last-seen=\"{0}\"/>",
            now - 400 * DAY
        );
        computer.write("/home/.local/share/gnome-shell/application_state", &seen);
        let programs = computer.programs(false);
        let listing = programs.list(None);
        assert_eq!(computer.calls().lines().count(), 3, "whose files, which architecture, about the packages");
        let names: Vec<&str> = listing.programs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Office", "Shell", "Writer", "XTerm"], "an app of no package isn't here");
        let xterm = named(&listing, "XTerm");
        assert_eq!((xterm.others.clone(), xterm.bytes), (vec!["UXTerm".to_owned()], Some(2445 << 10)));
        // GNOME never saw UXTerm, so nothing says the package is unused.
        assert!(!xterm.is_unused(6, now) && xterm.last_opened.is_some());
        assert!(named(&listing, "Office").is_unused(6, now));
        assert!(named(&listing, "Shell").refusal.is_some(), "it has the desktop's session");
        assert_eq!(listing.find("xterm").len(), 1);
        assert_eq!((listing.find("uxterm").len(), listing.find("xter").len()), (1, 0));
    }

    #[test]
    fn apt_removes_what_was_shown_as_administrator() {
        let computer = debian();
        let (programs, rules) = (computer.programs(false), computer.rules());
        let listing = programs.list(None);
        let xterm = named(&listing, "XTerm");
        let preview = programs.preview(&xterm, &listing, &rules).unwrap();
        assert!(!computer.calls().contains("dpkg --remove"), "a preview changes nothing");
        assert_eq!((preview.confirmation.as_str(), preview.also.len()), ("xterm", 0));
        let command = preview.command.clone().unwrap().join(" ").replace(&computer.root, "");
        assert_eq!(command, "/tools/pkexec /tools/dpkg --remove xterm");

        computer.write("/refuse", "");
        assert!(matches!(programs.uninstall(&preview, &listing, &rules), Err(Error::Cancelled)));
        std::fs::remove_file(format!("{}/refuse", computer.root)).unwrap();
        computer.calls();
        let removed = programs.uninstall(&preview, &listing, &rules).unwrap();
        assert!(removed.is_gone, "{removed:?}");
        assert!(computer.calls().contains("\ndpkg --remove xterm\n"));
        assert!(programs.preview(&xterm, &listing, &rules).is_err(), "it's gone");
    }

    #[test]
    fn what_goes_along_is_shown_and_typed_and_the_system_stays() {
        let computer = debian();
        let (programs, rules) = (computer.programs(true), computer.rules());
        let listing = programs.list(None);
        let office = named(&listing, "Office");
        let preview = programs.preview(&office, &listing, &rules).unwrap();
        assert_eq!(preview.confirmation, "office office-writer");
        assert_eq!(preview.also, [Also { package: "office-writer".into(), app: Some("Writer".into()) }]);
        assert!(!preview.command.as_ref().unwrap()[0].contains("pkexec"), "root needs nobody's password");

        // Since then something the system needs would go too.
        computer.write("/worse", "");
        computer.calls();
        let error = programs.uninstall(&preview, &listing, &rules).unwrap_err().to_string();
        assert!(error.contains("core would go with it"), "{error}");
        assert!(!computer.calls().contains("dpkg --remove"));
        let error = programs.preview(&named(&listing, "Shell"), &listing, &rules).unwrap_err().to_string();
        assert!(error.contains("your desktop needs it"), "{error}");
        // Found out again even when the list didn't know.
        let shell = Program { refusal: None, ..named(&listing, "Shell") };
        assert!(programs.preview(&shell, &listing, &rules).is_err());
    }

    #[test]
    fn what_comes_to_need_it_after_the_last_look_stays() {
        let computer = debian();
        let (programs, rules) = (computer.programs(false), computer.rules());
        let listing = programs.list(None);
        let office = named(&listing, "Office");
        let preview = programs.preview(&office, &listing, &rules).unwrap();
        assert_eq!(preview.by_hand, "sudo dpkg --remove office-writer office");
        // Something is installed while the password is typed. apt would now
        // take the core too.
        computer.tool("pkexec", r#"touch "$R/late" "$R/worse"; exec "$@""#);
        let error = programs.uninstall(&preview, &listing, &rules).unwrap_err().to_string();
        assert!(
            error.starts_with("Office wasn't uninstalled, but office-writer went. late depends on office."),
            "{error}"
        );
        assert!(computer.calls().contains("\ndpkg --remove office-writer office\n"));
        assert!(!paths::exists(&format!("{}/gone-core", computer.root)));
    }

    #[test]
    fn what_apt_or_dpkg_would_refuse_isnt_offered() {
        let computer = debian();
        let (programs, rules) = (computer.programs(true), computer.rules());
        let listing = programs.list(None);
        let why = |name: &str| programs.preview(&named(&listing, name), &listing, &rules).unwrap_err().to_string();
        computer.write("/hold-office-writer", "");
        assert!(why("Office").contains("apt-mark unhold office-writer"), "{}", why("Office"));
        computer.write("/held-back", "");
        assert!(why("XTerm").contains("dpkg can't remove xterm: no such thing"), "{}", why("XTerm"));
    }

    /// What's open is known by the package's files.
    #[test]
    fn a_package_whose_files_arent_known_stays() {
        let fedora = Computer::new();
        fedora.app("made", "Made Up");
        fedora.tool(
            "rpm",
            r#"case "$1" in
-qf) printf 'P\tmade\tmade-1-1.x86_64\t1-1\t100\t1700000000\nF\t/usr/share/applications/made.desktop\n';;
-ql) echo "database is locked" >&2; exit 1;;
esac"#,
        );
        let arch = Computer::new();
        arch.app("made", "Made Up");
        arch.write("/var/lib/pacman/local/made-1-1/desc", "");
        arch.tool(
            "pacman",
            r#"case "$1" in
-Qo) echo "$R/usr/share/applications/made.desktop is owned by made 1-1";;
-Rp) echo made;;
-Qlq) echo "database is locked" >&2; exit 1;;
esac"#,
        );
        for computer in [fedora, arch] {
            let (programs, rules) = (computer.programs(true), computer.rules());
            let listing = programs.list(None);
            let error = programs.preview(&named(&listing, "Made Up"), &listing, &rules).unwrap_err().to_string();
            assert!(error.contains("which files would go: database is locked"), "{error}");
        }
    }

    #[test]
    fn an_open_app_stays_and_so_does_everything_without_pkexec() {
        let computer = debian();
        let mut programs = computer.programs(false);
        std::fs::remove_file(format!("{}/tools/pkexec", computer.root)).unwrap();
        let listing = programs.list(None);
        let xterm = named(&listing, "XTerm");
        let preview = programs.preview(&xterm, &listing, &computer.rules()).unwrap();
        assert_eq!((&preview.command, preview.by_hand.as_str()), (&None, "sudo dpkg --remove xterm"));
        let error = programs.uninstall(&preview, &listing, &computer.rules()).unwrap_err().to_string();
        assert!(error.contains("Run it yourself: sudo dpkg --remove xterm"), "{error}");

        programs.open = || vec![RunningApp { name: "xterm".into(), id: "xterm".into(), pid: 9, path: String::new() }];
        assert!(named(&programs.list(None), "XTerm").is_open);
        // By its file, when it calls itself something else.
        programs.open = || {
            let root = OPEN_IN.with_borrow(Clone::clone);
            vec![RunningApp {
                name: "koi8rxterm".into(),
                id: String::new(),
                pid: 9,
                path: format!("{root}/usr/bin/xterm"),
            }]
        };
        OPEN_IN.set(computer.root.clone());
        let error = programs.preview(&xterm, &listing, &computer.rules()).unwrap_err().to_string();
        assert!(error.contains("koi8rxterm is open"), "{error}");
        let odd = Program { target: "--yes".into(), ..xterm };
        assert!(programs.preview(&odd, &listing, &computer.rules()).is_err());
    }

    #[test]
    fn rpm_and_pacman_say_who_needs_a_package() {
        let fedora = Computer::new();
        fedora.app("made", "Made Up");
        fedora.app("lib", "Library Viewer");
        fedora.app("dnf-app", "Protected");
        fedora.write("/etc/dnf/protected.d/x.conf", "dnf-app\n");
        fedora.tool(
            "rpm",
            r#"case "$1" in
-qf) for p in made lib dnf-app; do printf 'P\t%s\t%s-1-1.x86_64\t1-1\t100\t1700000000\nF\t/usr/share/applications/%s.desktop\n' $p $p $p; done;;
-e) if [ "$2" = --test ]; then [ $4 = lib-1-1.x86_64 ] && { echo "	lib is needed by (installed) made-1-1.x86_64" >&2; exit 1; }; exit 0; fi
    touch "$R/gone-$3";;
-q) [ ! -e "$R/gone-$3" ];;
esac"#,
        );
        let programs = fedora.programs(true);
        let rules = fedora.rules();
        let listing = programs.list(None);
        assert_eq!(fedora.calls().lines().count(), 1);
        let error = programs.preview(&named(&listing, "Library Viewer"), &listing, &rules).unwrap_err().to_string();
        assert!(error.contains("Made Up needs lib"), "{error}");
        assert!(named(&listing, "Protected").refusal.is_some());
        let preview = programs.preview(&named(&listing, "Made Up"), &listing, &rules).unwrap();
        assert!(programs.uninstall(&preview, &listing, &rules).unwrap().is_gone);
        assert!(fedora.calls().contains("rpm -e -- made-1-1.x86_64\n"));
        fedora.write("/run/ostree-booted", "");
        assert!(named(&programs.list(None), "Made Up").refusal.unwrap().contains("rpm-ostree"));

        let arch = Computer::new();
        arch.app("made", "Made Up");
        arch.app("held", "Held");
        arch.write("/var/lib/pacman/local/made-1-1/desc", "%SIZE%\n5000\n\n%INSTALLDATE%\n1700000000\n");
        arch.tool("pacman-conf", "echo pacman; echo held");
        arch.tool(
            "pacman",
            r#"case "$1" in
-Qo) for p in made held; do echo "$R/usr/share/applications/$p.desktop is owned by $p 1-1"; done;;
-Rp) echo $5;;
-R) touch "$R/gone-$4";;
-Qq) [ ! -e "$R/gone-$3" ];;
esac"#,
        );
        let programs = arch.programs(true);
        let rules = arch.rules();
        let listing = programs.list(None);
        let made = named(&listing, "Made Up");
        assert_eq!((made.bytes, made.installed), (Some(5000), Some(1_700_000_000)));
        assert!(programs.preview(&named(&listing, "Held"), &listing, &rules).is_err());
        let preview = programs.preview(&made, &listing, &rules).unwrap();
        assert!(programs.uninstall(&preview, &listing, &rules).unwrap().is_gone);
        assert!(arch.calls().contains("pacman -R --noconfirm -- made\n"));
    }

    #[test]
    fn a_snap_goes_unless_another_uses_it_or_the_system_does() {
        let computer = Computer::new();
        computer.write("/var/lib/snapd/desktop/applications/snappy_snappy.desktop", SNAP);
        let base = SNAP.replace("Snappy", "Base").replace("snappy", "core22");
        computer.write("/var/lib/snapd/desktop/applications/core22_x.desktop", &base);
        computer.write("/snap/snappy/current/meta/snap.yaml", "name: snappy\nversion: '3'\n");
        computer.write("/snap/core22/current/meta/snap.yaml", "name: core22\ntype: base\n");
        computer.write("/var/lib/snapd/snaps/snappy_1.snap", "12345");
        computer.write("/var/lib/snapd/snaps/snappy_2.snap", "12345");
        computer.write("/var/lib/snapd/snaps/snappy_other_2.snap", "12345");
        computer.tool(
            "snap",
            r#"case "$1" in
connections) echo "Interface Plug Slot Notes"; [ -e "$R/used" ] && echo "content user:x snappy:x -"; true;;
remove) rm "$R/var/lib/snapd/desktop/applications/snappy_snappy.desktop";;
esac"#,
        );
        let (programs, rules) = (computer.programs(true), computer.rules());
        let listing = programs.list(None);
        assert_eq!(computer.calls(), "", "snapd's files say it all");
        let snappy = named(&listing, "Snappy");
        assert_eq!((snappy.bytes, snappy.version.as_str()), (Some(10), "3"));
        assert!(named(&listing, "Base").refusal.is_some());
        computer.write("/used", "");
        assert!(programs.preview(&snappy, &listing, &rules).unwrap_err().to_string().contains("user needs snappy"));
        std::fs::remove_file(format!("{}/used", computer.root)).unwrap();
        let preview = programs.preview(&snappy, &listing, &rules).unwrap();
        assert!(preview.notes[0].contains("deletes its data"));
        assert!(programs.uninstall(&preview, &listing, &rules).unwrap().is_gone);
    }

    #[test]
    fn data_goes_only_once_nothing_has_its_name() {
        let computer = Computer::new();
        let home = format!("{}/home", computer.root);
        let id = "dev.mamad.BallastMadeUp";
        computer.write(&format!("/home/.var/app/{id}/config/x"), "x");
        let level = |rules: &Rules, path: &str, id: &str| rules.leftovers(path, id).level;
        let (rules, path) = (computer.rules(), format!("{home}/.var/app/{id}"));
        assert_eq!(level(&rules, &path, id), Level::Caution);
        assert_eq!(level(&rules, &path, "dev.mamad.Other"), Level::Blocked);
        assert_eq!(level(&rules, &format!("{home}/.var/app"), ".."), Level::Blocked);
        assert_eq!(level(&rules, &format!("{home}/.var/app/dev.mamad.Gone"), "dev.mamad.Gone"), Level::Blocked);
        let protected = Rules::new(System::Linux, &home, Inventory::default(), &[format!("{path}/config")]);
        assert_eq!(level(&protected, &path, id), Level::Blocked);
        let mut open = computer.rules();
        open.apps.running.push(RunningApp { name: "Made Up".into(), id: id.into(), pid: 9, path: String::new() });
        assert_eq!(level(&open, &path, id), Level::QuitFirst);
        // A link to somewhere else isn't its folder.
        let link = format!("{home}/.var/app/dev.mamad.Link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(level(&rules, &link, "dev.mamad.Link"), Level::Blocked);
        computer.write(&format!("/home/.local/share/flatpak/app/{id}/x"), "");
        assert_eq!(level(&rules, &path, id), Level::Blocked, "it's installed again");
        // Also in a place of an administrator's own.
        let settings = format!("[Installation \"more\"]\nPath = {}/more\n", computer.root);
        computer.write("/etc/flatpak/installations.d/more.conf", &settings);
        computer.write("/more/app/dev.mamad.Elsewhere/x", "");
        assert!(flatpak::is_installed("dev.mamad.Elsewhere", &home, &computer.root));
        assert!(!flatpak::is_installed("dev.mamad.Gone", &home, &computer.root));
        // Nowhere else does its name make it anyone's to take.
        assert_eq!(rules.assess(&path, true).level, Level::Blocked);
    }

    #[test]
    fn windows_apps_come_from_the_registry_and_its_packages() {
        fn made_up() -> Registry {
            let foo = &[
                ("DisplayName", "Foo 2.1"),
                ("InstallLocation", r"C:\Program Files\Foo"),
                ("UninstallString", r#""C:\Program Files\Foo\unins000.exe" /x"#),
                ("EstimatedSize", "1000"),
                ("InstallDate", "20240131"),
            ];
            Registry {
                entries: vec![
                    entry("Foo_is1", foo),
                    entry("Foo_copy", foo),
                    entry("Part", &[("DisplayName", "Part"), ("SystemComponent", "1")]),
                    entry("KB1", &[("DisplayName", "Update"), ("ParentKeyName", "Office")]),
                    entry("Lost", &[("DisplayName", "Lost"), ("UninstallString", r"C:\gone.exe")]),
                    entry("VC", &[("DisplayName", "Microsoft Visual C++ 2022 X64"), ("WindowsInstaller", "1")]),
                ],
                opened: vec![(r"C:\Program Files\Foo\foo.exe".into(), 1_700_000_000)],
                starts: Vec::new(),
                packages: ["Notes", "Shell", "Part"]
                    .map(|name| registry::Package {
                        full: format!("Example.{name}_1.0.0.0_x64__8wekyb3d8bbwe"),
                        folder: if name == "Shell" { r"C:\Windows\SystemApps\S".into() } else { String::new() },
                        installed: Some(1_700_000_000),
                        apps: if name == "Part" { Vec::new() } else { vec![name.to_owned()] },
                    })
                    .into(),
                distros: Vec::new(),
                folders: folders(),
            }
        }
        let computer = Computer::new();
        computer.write("/C/Program Files/Foo/unins000.exe", "");
        computer.tool("powershell", r#"[ -e "$R/part" ] && echo "True System" || echo "False Store""#);
        let mut programs = computer.programs(false);
        programs.system = System::Windows;
        programs.registry = made_up;
        let rules = Rules::new(System::Windows, "C:/Users/me", Inventory::default(), &[]);
        let listing = programs.list(None);
        assert_eq!(computer.calls(), "", "the registry says it all");
        let names: Vec<(&str, bool)> =
            listing.programs.iter().map(|p| (p.name.as_str(), p.refusal.is_none())).collect();
        let expected = [
            ("Foo 2.1", true),
            ("Lost", false),
            ("Microsoft Visual C++ 2022 X64", false),
            ("Notes", true),
            ("Shell", false),
        ];
        assert_eq!(names, expected);
        let foo = named(&listing, "Foo 2.1");
        assert_eq!((foo.bytes, foo.installed.map(crate::dates::day)), (Some(1_024_000), Some("Jan 31, 2024".into())));
        assert!(foo.is_unused(6, unix_now()));
        let preview = programs.preview(&foo, &listing, &rules).unwrap();
        assert_eq!(preview.command.unwrap(), ["C:/Program Files/Foo/unins000.exe", "/x"]);
        assert!(preview.removes.is_empty() && preview.notes[0].contains("its own uninstaller"));
        let preview = programs.preview(&named(&listing, "Notes"), &listing, &rules).unwrap();
        assert!(preview.by_hand.contains("Remove-AppxPackage -Package 'Example.Notes_1.0.0.0_x64__8wekyb3d8bbwe'"));
        computer.write("/part", "");
        let error = programs.preview(&named(&listing, "Notes"), &listing, &rules).unwrap_err().to_string();
        assert!(error.contains("part of Windows"), "{error}");
        let protected =
            Rules::new(System::Windows, "C:/Users/me", Inventory::default(), &["C:/Program Files/Foo".into()]);
        assert!(programs.preview(&foo, &listing, &protected).is_err());

        // A Linux system in an app's data, made since the list was.
        std::fs::remove_file(format!("{}/part", computer.root)).unwrap();
        let disk = "/home/AppData/Local/Packages/Example.Notes_8wekyb3d8bbwe/LocalState/ext4.vhdx";
        let disk = computer.write(disk, "");
        let error = programs.preview(&named(&listing, "Notes"), &listing, &rules).unwrap_err().to_string();
        assert!(error.contains("whole Linux system"), "{error}");
        assert_eq!(named(&programs.list(None), "Notes").refusal, Some(error));
        std::fs::remove_file(disk).unwrap();
        assert_eq!(named(&programs.list(None), "Notes").refusal, None);
        // Or one that's kept elsewhere.
        programs.registry = || Registry { distros: vec!["Example.Notes_8wekyb3d8bbwe".into()], ..made_up() };
        assert!(named(&programs.list(None), "Notes").refusal.is_some());
    }
}

/// For whoever reads a test's output: what the system really answered.
fn show(listing: &Listing) {
    for p in &listing.programs {
        let opened = p.last_opened.as_ref().map(|o| o.at);
        let (source, package) = (p.source.word(), &p.package);
        println!(
            "{} | {source} | {package} | {:?} {:?} {opened:?} | {} | {:?}",
            p.name, p.bytes, p.installed, p.path, p.refusal
        );
    }
}

/// Reads the real list of the computer the tests run on, and changes nothing.
#[test]
fn the_real_list_can_be_read() {
    let programs = Programs::current();
    let start = std::time::Instant::now();
    let listing = programs.list(None);
    println!("listed in {:?}", start.elapsed());
    println!("{} apps, problems: {:?}", listing.programs.len(), listing.problems);
    show(&listing);
    let is_known = |p: &Program| !p.name.is_empty() && p.installed.is_none_or(|at| at > 0 && at < unix_now() + DAY);
    assert!(listing.programs.iter().all(is_known));
    assert!(listing.problems.is_empty(), "{:?}", listing.problems);
    if cfg!(windows) {
        assert!(!listing.programs.is_empty(), "GitHub's computers have programs");
    }
}

/// Windows' own `reg` stands in for an uninstaller that takes itself off the
/// list: a key made up for this, under this account. Only on GitHub's
/// computers, as it changes the registry.
#[cfg(windows)]
#[test]
#[ignore = "writes to the registry"]
fn a_real_uninstaller_runs() {
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\BallastMadeUp";
    let reg = r"C:\Windows\System32\reg.exe";
    let add = |name: &str, value: &str| {
        let line = ["add", key, "/v", name, "/d", value, "/f"];
        assert!(std::process::Command::new(reg).args(line).status().unwrap().success());
    };
    add("DisplayName", "Ballast Made Up");
    add("UninstallString", &format!("\"{reg}\" delete {key} /f"));
    let programs = Programs::current();
    let start = std::time::Instant::now();
    let listing = programs.list(None);
    println!("listed in {:?}", start.elapsed());
    show(&listing);
    let program = listing.find("Ballast Made Up")[0];
    let rules = Rules::new(System::Windows, paths::home(), Inventory::default(), &[]);
    let preview = programs.preview(program, &listing, &rules).unwrap();
    println!("{preview:?}");
    // What Windows says about its packages, which only PowerShell knows.
    let powershell = programs.tool("powershell").unwrap();
    for package in listing.programs.iter().filter(|p| p.source == Source::Packaged) {
        let start = std::time::Instant::now();
        let answer = programs.check_removable(&powershell, package);
        println!("{}: {answer:?} after {:?}", package.name, start.elapsed());
        let is_answer = |e: &Error| e.to_string().contains("part of Windows");
        assert!(answer.as_ref().err().is_none_or(is_answer), "{answer:?}");
    }
    let removed = programs.uninstall(&preview, &listing, &rules).unwrap();
    assert!(removed.is_gone, "{removed:?}");
    assert!(programs.preview(program, &listing, &rules).is_err());
}

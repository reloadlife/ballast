//! Against what the tools really printed: Snapper 0.10.6, Timeshift 24.01.1
//! and btrfs-progs 6.6.3, on a Btrfs image made for it. ZFS's and Windows'
//! answers are written after their documentation.

use super::*;
use crate::dates::to_iso;

const NOW: i64 = 1_798_743_600; // 2026-12-31 19:00 UTC

fn row(number: u64, kind: &str, day: u32, more: &str) -> String {
    format!(
        r#"{{"subvolume":"/","number":{number},"default":false,"active":false,"type":"{kind}","date":"2026-12-{day:02} 10:00:00","cleanup":"number","description":"","read-only":true{more}}}"#
    )
}

fn snapper(rows: &[String]) -> String {
    let current = r#"{"subvolume":"/","number":0,"default":false,"active":false,"type":"single","pre-number":null,"date":"","cleanup":"","description":"current","userdata":null,"read-only":false}"#;
    format!(r#"{{"root":[{current},{}]}}"#, rows.join(","))
}

fn kept(snapshots: &[Snapshot], id: &str) -> Option<String> {
    snapshots.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("{id}")).kept.clone()
}

/// The ids of each step, short.
fn names(steps: &[Step]) -> Vec<String> {
    steps.iter().map(|s| s.snapshots.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join("+")).collect()
}

#[test]
fn snapper_is_read_as_it_prints() {
    let text = r#"{ "trial": [
    { "subvolume": "/data", "number": 0, "default": false, "active": false, "type": "single", "pre-number": null,
      "date": "", "user": "root", "cleanup": "", "description": "current", "userdata": null },
    { "subvolume": "/data", "number": 1, "default": false, "active": false, "type": "single", "pre-number": null,
      "date": "2026-12-31 19:01:32", "user": "root", "cleanup": "timeline", "description": "first, one", "userdata": null },
    { "subvolume": "/data", "number": 2, "default": false, "active": false, "type": "pre", "pre-number": null,
      "date": "2026-12-31 19:01:32", "user": "root", "cleanup": "number", "description": "apt \"q\"", "userdata": null },
    { "subvolume": "/data", "number": 3, "default": false, "active": false, "type": "post", "pre-number": 2,
      "date": "2026-12-31 19:01:32", "user": "root", "cleanup": "number", "description": "", "userdata": null },
    { "subvolume": "/data", "number": 4, "default": false, "active": false, "type": "single", "pre-number": null,
      "date": "2026-12-31 19:01:32", "user": "root", "cleanup": "", "description": "imp", "userdata": { "important": "yes" } },
    { "subvolume": "/data", "number": 5, "default": false, "active": false, "type": "single", "pre-number": null,
      "date": "2026-12-31 19:01:32", "user": "root", "cleanup": "", "description": "last", "userdata": null } ] }"#;
    let (mut found, configs) = linux::read_snapper(text, NOW, |_| Some(true)).unwrap();
    judge(&mut found);
    assert_eq!(configs, ["trial"]);
    assert_eq!(found.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["1", "2", "3", "4", "5"]);
    assert_eq!(found[0].taken.map(to_iso).unwrap(), "2026-12-31T19:01:32Z");
    assert_eq!((found[0].place.as_str(), found[0].note.as_str()), ("/data", "first, one"));
    assert_eq!(found[1].note, "apt \"q\", before a change");
    assert_eq!(found[4].note, "last, Snapper never removes it by itself");
    assert!(kept(&found, "snapper:trial:4").unwrap().contains("important"));
    assert!(kept(&found, "snapper:trial:5").unwrap().contains("newest"));
    let survey = Survey { snapshots: found, ..Survey::default() };
    assert_eq!(names(&oldest(&survey, 9)), ["1", "2+3"]);
    assert_eq!(names(&oldest(&survey, 1)), ["1"]);
    assert!(linux::read_snapper("Failure (org.freedesktop.DBus.Error.FileNotFound).", NOW, |_| None).is_none());
}

#[test]
fn what_the_system_needs_stays() {
    let rows = [
        row(1, "single", 1, "").replace(r#""active":false"#, r#""active":true"#),
        row(2, "single", 2, "").replace(r#""default":false"#, r#""default":true"#),
        row(3, "single", 3, "").replace(r#""read-only":true"#, r#""read-only":false"#),
        row(4, "pre", 4, ""),
        row(5, "post", 5, r#","pre-number":4,"userdata":{"important":"yes"}"#),
        row(6, "pre", 6, ""),
        row(7, "post", 7, r#","pre-number":99"#),
        row(8, "single", 8, ""),
        row(9, "pre", 31, ""),
        row(10, "single", 9, "").replace("2026-12-09 10:00:00", ""),
    ];
    let (mut found, _) = linux::read_snapper(&snapper(&rows), NOW, |_| None).unwrap();
    judge(&mut found);
    let why = |number: u64| kept(&found, &format!("snapper:root:{number}")).unwrap_or_default();
    for (number, word) in [
        (1, "running"),
        (2, "next time"),
        (3, "written"),
        (4, "snapper:root:5"),
        (5, "important"),
        (8, "newest"),
        (9, "going on"),
        (10, "when"),
    ] {
        assert!(why(number).contains(word), "{number}: {}", why(number));
    }
    // A change long over, and one whose other half is gone.
    assert_eq!((why(6), why(7)), (String::new(), String::new()));
}

#[test]
fn the_newest_of_each_place_stays() {
    let of = |place: &str, number: u64, taken: i64| {
        let key = Key::Snapper { config: place.into(), number };
        Snapshot::new(format!("{place}{number}"), Tool::Snapper, place, &number.to_string(), Some(taken), key)
    };
    let mut found = vec![of("/", 10, 5), of("/", 9, 5), of("/home", 1, 1), of("/", 2, 2)];
    judge(&mut found);
    let left: Vec<&str> = found.iter().filter(|s| s.can_remove()).map(|s| s.id.as_str()).collect();
    assert_eq!(left, ["/2", "/9"]);
}

#[test]
fn a_plan_takes_whole_pairs_and_nothing_that_stays() {
    let rows = [
        row(1, "pre", 1, ""),
        row(2, "single", 2, ""),
        row(3, "post", 3, r#","pre-number":1"#),
        row(4, "single", 4, ""),
    ];
    let (mut found, _) = linux::read_snapper(&snapper(&rows), NOW, |_| None).unwrap();
    judge(&mut found);
    let survey = Survey { snapshots: found, ..Survey::default() };
    let ids = |list: &[&str]| list.iter().map(|n| format!("snapper:root:{n}")).collect::<Vec<_>>();
    assert_eq!(names(&plan(&survey, &ids(&["3"])).unwrap()), ["1+3"]);
    assert_eq!(names(&plan(&survey, &ids(&["2", "1", "3", "2"])).unwrap()), ["1+3", "2"]);
    assert!(plan(&survey, &ids(&["2", "4"])).unwrap_err().to_string().contains("newest"));
    assert!(plan(&survey, &ids(&["12"])).unwrap_err().to_string().contains("no snapshot snapper:root:12"));
}

#[test]
fn timeshift_is_read_as_it_prints() {
    let text = "Mounted '/dev/loop1' at '/run/timeshift/7853/backup'\nbtrfs: Quotas are not enabled\nDevice : /dev/loop1\n\
        UUID   : c4b370b1-7d93-439d-9139-2a971fabef23\nPath   : /run/timeshift/7853/backup\nMode   : BTRFS\nStatus : OK\n\
        4 snapshots, 1.9 GB free\n\nNum     Name                 Tags  Description    \n\
        ------------------------------------------------------------------------------\n\
        0    >  2026-12-31_19-05-23  D     number  1, ok  \n1    >  2026-12-31_19-05-25  D W   number  2, ok  \n\
        2    >  odd                                       \n\n";
    let found = linux::read_timeshift(text).unwrap();
    assert_eq!(found.len(), 3);
    assert_eq!(found[0].taken, Some(from_local(dates::from_iso("2026-12-31T19:05:23Z").unwrap())));
    assert_eq!((found[0].place.as_str(), found[0].id.as_str()), ("/dev/loop1", "timeshift:2026-12-31_19-05-23"));
    assert_eq!(found[1].note, "number  2, ok, daily, weekly");
    assert!(!found[2].can_remove());
    let none = "Device : /dev/loop1\nMode   : BTRFS\nStatus : No snapshots on this device\n\nNo snapshots found\n";
    assert_eq!(linux::read_timeshift(none).unwrap(), []);
    let away = "Device : Not Selected\n\nNo snapshots found\n";
    assert!(linux::read_timeshift(away).unwrap_err().unwrap().contains("isn't connected"));
    assert_eq!(linux::read_timeshift("Another instance of this application is running").unwrap_err(), None);
}

#[test]
fn zfs_removes_only_what_the_automatic_one_made() {
    let text = "tank\tfilesystem\t1790000000\t9000\t0\t-\t-\n\
        tank/home\tfilesystem\t1790000000\t9000\t5000\t-\t-\n\
        tank/home@zfs-auto-snap_daily-2026-12-01-0525\tsnapshot\t1796102700\t100\t-\t0\t-\n\
        tank/home@zfs-auto-snap_daily-2026-12-02-0525\tsnapshot\t1796189100\t200\t-\t1\t-\n\
        tank/home@zfs-auto-snap_daily-2026-12-03-0525\tsnapshot\t1796275500\t300\t-\t0\ttank/copy\n\
        tank/home@before-move\tsnapshot\t1796275501\t400\t-\t0\t-\n\
        tank/home@zfs-auto-snap_hourly-2026-12-04-0517\tsnapshot\t1796361420\t0\t-\t0\t\n";
    let (mut found, space) = linux::read_zfs(text).unwrap();
    judge(&mut found);
    assert_eq!((space.len(), space[0].place.as_str(), space[0].bytes), (1, "tank/home", Some(5000)));
    let survey = Survey { snapshots: found, ..Survey::default() };
    assert_eq!(names(&oldest(&survey, 9)), ["zfs-auto-snap_daily-2026-12-01-0525"]);
    let why = |name: &str| kept(&survey.snapshots, &format!("zfs:tank/home@{name}")).unwrap();
    assert!(why("zfs-auto-snap_daily-2026-12-02-0525").contains("holds on"));
    assert!(why("zfs-auto-snap_daily-2026-12-03-0525").contains("tank/copy"));
    assert!(why("before-move").contains("only shown"));
    assert!(why("zfs-auto-snap_hourly-2026-12-04-0517").contains("newest"));
    assert!(linux::read_zfs("tank\tfilesystem\n").is_none());
    // Names that mean several snapshots, or none of its own.
    for odd in
        ["zfs-auto-snap_a%b-2026-12-01-0525", "zfs-auto-snap_a,b-2026-12-01-0525", "zfs-auto-snap_-2026-12-01-0525"]
    {
        assert_eq!(linux::automatic(odd), None, "{odd}");
    }
    for odd in ["zfs-auto-snap_daily", "zfs-auto-snap_é2026-12-01-0525", "autosnap_2026-12-01_05:25:00_daily"] {
        assert_eq!(linux::automatic(odd), None, "{odd}");
    }
}

#[test]
fn windows_keeps_the_last_restore_point() {
    let text = r#"{"points":[
        {"number":41,"taken":"20261201100000.123456-000","note":"Windows Update","kind":18},
        {"number":42,"taken":"20261205100000.000000-000","note":"Installed Thing","kind":0},
        {"number":43,"taken":"20261209100000.000000-000","note":"","kind":7}],
      "copies":[
        {"id":"{11111111-2222-3333-4444-555555555555}","drive":"C:\\","taken":"2026-12-01T10:00:20Z","visible":true,"plain":false,"exposed":true,"state":12},
        {"id":"{21111111-2222-3333-4444-555555555555}","drive":"C:\\","taken":"2026-12-05T10:00:20Z","visible":true,"plain":false,"exposed":false,"state":12},
        {"id":"{31111111-2222-3333-4444-555555555555}","drive":"D:\\","taken":"2026-12-05T10:00:20Z","visible":true,"plain":true,"exposed":false,"state":12},
        {"id":"{41111111-2222-3333-4444-555555555555}","drive":"D:\\","taken":"2026-12-06T10:00:20Z","visible":true,"plain":true,"exposed":false,"state":12},
        {"id":"{51111111-2222-3333-4444-555555555555}","drive":"D:\\","taken":"2026-12-04T10:00:20Z","visible":false,"plain":false,"exposed":false,"state":5}],
      "space":[{"drive":"C:\\","used":3221225472,"most":10737418240},{"drive":"D:\\","used":1024,"most":1.8446744073709552E+19}],
      "problem":null}"#;
    let mut survey = windows::read(text, "C:").unwrap();
    judge(&mut survey.snapshots);
    assert_eq!(survey.snapshots.len(), 6);
    assert!(kept(&survey.snapshots, "restore-point:41").unwrap().contains("using"));
    assert!(kept(&survey.snapshots, "restore-point:43").unwrap().contains("newest"));
    let ids: Vec<String> = oldest(&survey, 9).iter().map(Step::name).collect();
    assert_eq!(ids, ["restore-point:42", "shadow:{31111111-2222-3333-4444-555555555555}"]);
    assert_eq!((survey.space[0].bytes, survey.space[0].limit), (Some(3 << 30), Some(10 << 30)));
    assert_eq!((survey.space[1].place.as_str(), survey.space[1].limit), ("D:", None));

    // Each copy belongs to the nearest point, and one of another drive may go
    // with it: that's said, and nobody may be using it.
    let copy = |drive: &str, time: &str, exposed: bool| {
        format!(
            r#"{{"id":"{{61111111-2222-3333-4444-555555555555}}","drive":"{drive}:\\","taken":"2026-12-01T{time}Z","visible":true,"plain":false,"exposed":{exposed},"state":12}}"#
        )
    };
    let with = |copies: &[String]| {
        let text = format!(
            r#"{{"points":[{{"number":1,"taken":"20261201100000.0-000","note":"","kind":7}},{{"number":2,"taken":"20261201100200.0-000","note":"","kind":7}},{{"number":3,"taken":"20261202100000.0-000","note":"","kind":7}}],"copies":[{}],"space":[],"problem":null}}"#,
            copies.join(",")
        );
        let mut snapshots = windows::read(&text, "C:").unwrap().snapshots;
        judge(&mut snapshots);
        snapshots
    };
    let found = with(&[copy("C", "10:02:05", true), copy("D", "10:00:05", false)]);
    assert!(found[0].can_remove() && kept(&found, "restore-point:2").unwrap().contains("using"));
    assert_eq!((found.len(), found[0].along.as_slice()), (4, &["D:".to_owned()][..]));
    let other = found.iter().find(|s| s.tool == Tool::Unknown).unwrap();
    assert!(other.kept.as_ref().unwrap().contains("restore-point:1"));
    assert!(kept(&with(&[copy("D", "10:00:05", true)]), "restore-point:1").unwrap().contains("using"));

    // Windows Server has no System Restore, and one point is the last one.
    let survey = windows::read(r#"{"points":null,"copies":[],"space":[],"problem":null}"#, "C:").unwrap();
    assert_eq!(survey, Survey::default());
    let one = r#"{"points":[{"number":7,"taken":"20261201100000.0-000","note":"x","kind":7}],"copies":[],"space":[],"problem":null}"#;
    let mut survey = windows::read(one, "C:").unwrap();
    judge(&mut survey.snapshots);
    assert!(oldest(&survey, 1).is_empty());
    assert!(windows::read("Access denied", "C:").is_none());
}

#[test]
fn a_history_that_cannot_be_written_hides_nothing() {
    let done = Removed { gone: vec!["a".into()], left: vec!["b".into()], freed: 5, ..Removed::default() };
    let noted = done.clone().noted_by(|_| Err(Error::other("No space.")));
    assert_eq!((&noted.gone, &noted.left), (&done.gone, &done.left));
    assert!(noted.problem.unwrap().ends_with("couldn't be written: No space."));
    let stuck = Removed { problem: Some("In use.".into()), ..done };
    assert_eq!(stuck.clone().noted_by(|_| Err(Error::other("No space."))), stuck);
    assert_eq!(stuck.clone().noted_by(|freed| if freed == 5 { Ok(()) } else { Err(Error::Cancelled) }), stuck);
}

fn host(system: System, root: &str) -> Host {
    let environment =
        BTreeMap::from([("PATH".to_owned(), format!("{root}/bin")), ("STATE".to_owned(), root.to_owned())]);
    Host { system, is_administrator: true, environment, root: root.into(), home: "/".into(), now: NOW }
}

#[test]
fn without_an_administrator_the_exact_command_is_shown() {
    let mut windows = host(System::Windows, "/nowhere");
    windows.is_administrator = false;
    let survey = windows.survey(&Tool::ALL);
    assert_eq!(survey.unread[0].command.as_deref(), Some("vssadmin list shadowstorage"));
    assert!(survey.snapshots.is_empty() && survey.unread.len() == 2);
}

/// Programs that answer like the real ones, on a PATH of their own.
#[cfg(unix)]
mod stand_ins {
    use std::cell::RefCell;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    struct Machine {
        _dir: tempfile::TempDir,
        root: String,
    }

    impl Machine {
        fn new() -> Self {
            let dir = tempfile::Builder::new().prefix("ballast-test-").tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap().to_str().unwrap().to_owned();
            let machine = Self { _dir: dir, root };
            machine.write("proc/self/mountinfo", "86 58 0:52 /@ / rw - btrfs /dev/made-up rw\n");
            machine.write("run/dbus/system_bus_socket", "");
            machine
        }

        fn write(&self, path: &str, text: &str) {
            let path = std::path::Path::new(&self.root).join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn read(&self, path: &str) -> String {
            std::fs::read_to_string(format!("{}/{path}", self.root)).unwrap_or_default()
        }

        fn program(&self, name: &str, script: &str) {
            let path = format!("bin/{name}");
            self.write(
                &path,
                &format!("#!/bin/sh\nPATH=/usr/bin:/bin\necho \"{name} $*\" >>\"$STATE/log\"\n{script}\n"),
            );
            let path = format!("{}/{path}", self.root);
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        /// Keeps one file for each snapshot, and removes what it's told to.
        fn snapper(&self, rows: &[String]) {
            self.write("etc/snapper/configs/root", "");
            for (index, row) in rows.iter().enumerate() {
                self.write(&format!("rows/{}", index + 1), row);
            }
            self.program(
                "snapper",
                r#"case " $* " in
                *" delete "*) shift 3
                    for n; do [ "$n" = "$(cat "$STATE/stuck" 2>/dev/null)" ] || rm "$STATE/rows/$n"; done
                    [ -e "$STATE/then" ] && . "$STATE/then"; exit 0;;
                *) printf '{"root":['; first=1
                    for f in "$STATE"/rows/*; do [ $first ] || printf ,; first=; cat "$f"; done; printf ']}';;
                esac"#,
            );
        }

        fn host(&self) -> Host {
            host(System::Linux, &self.root)
        }

        fn log(&self, word: &str) -> Vec<String> {
            self.read("log").lines().filter(|l| l.contains(word)).map(str::to_owned).collect()
        }
    }

    fn five() -> [String; 5] {
        [
            row(1, "single", 1, ""),
            row(2, "pre", 2, ""),
            row(3, "post", 3, r#","pre-number":2"#),
            row(4, "single", 4, ""),
            row(5, "single", 5, ""),
        ]
    }

    #[test]
    fn they_go_oldest_first_one_step_at_a_time() {
        let machine = Machine::new();
        machine.snapper(&five());
        let host = machine.host();
        let steps = oldest(&host.survey(&Tool::ALL), 9);
        let seen = RefCell::new(Vec::new());
        let done = host.remove(&steps, |i, step| seen.borrow_mut().push((i, step.name())), || false).unwrap();
        assert_eq!(done.gone.len(), 4);
        assert_eq!((done.left, done.problem), (vec![], None));
        assert_eq!(seen.borrow()[1], (1, "snapper:root:2 and snapper:root:3".into()));
        let deleted = machine.log("delete");
        assert_eq!(deleted, ["snapper -c root delete 1", "snapper -c root delete 2 3", "snapper -c root delete 4"]);
        // Once to list, once before and once after. Never the used space.
        let lists = machine.log(" list ");
        assert!(lists.len() == 3 && lists.iter().all(|l| l.contains("--disable-used-space")), "{lists:?}");
        assert_eq!(machine.log("btrfs"), [""; 0]);
    }

    #[test]
    fn it_stops_between_steps_and_says_what_is_left() {
        let machine = Machine::new();
        machine.snapper(&five());
        let host = machine.host();
        let steps = oldest(&host.survey(&Tool::ALL), 9);
        let count = RefCell::new(0);
        let done = host.remove(&steps, |_, _| *count.borrow_mut() += 1, || *count.borrow() == 1).unwrap();
        assert_eq!((done.gone.as_slice(), done.left.len()), (&["snapper:root:1".to_owned()][..], 3));
        assert_eq!(done.problem, None);
    }

    #[test]
    fn a_tool_that_only_says_it_did_is_found_out() {
        let machine = Machine::new();
        machine.snapper(&five());
        machine.write("stuck", "4");
        let host = machine.host();
        let steps = oldest(&host.survey(&Tool::ALL), 9);
        let done = host.remove(&steps, |_, _| {}, || false).unwrap();
        assert_eq!(done.left, ["snapper:root:4"]);
        assert!(done.problem.unwrap().contains("still there: snapper:root:4"));
    }

    #[test]
    fn what_changed_since_it_was_shown_stops_it() {
        let machine = Machine::new();
        machine.snapper(&five());
        let host = machine.host();
        let steps = oldest(&host.survey(&Tool::ALL), 9);
        // The newest one went meanwhile, so another has to stay.
        std::fs::remove_file(format!("{}/rows/5", machine.root)).unwrap();
        assert!(host.remove(&steps, |_, _| {}, || false).unwrap_err().to_string().contains("newest"));
        // Marked by somebody.
        machine.snapper(&five());
        machine.write("rows/1", &row(1, "single", 1, r#","userdata":{"important":"yes"}"#));
        assert!(host.remove(&steps, |_, _| {}, || false).unwrap_err().to_string().contains("important"));
        // Half of a pair nobody showed.
        machine.write("rows/1", &row(1, "pre", 1, ""));
        machine.write("rows/3", &row(3, "post", 3, r#","pre-number":1"#));
        let one = &steps[..1];
        assert!(host.remove(one, |_, _| {}, || false).unwrap_err().to_string().contains("changed in the meantime"));
        // Numbers are given out again.
        machine.write("rows/3", &row(3, "single", 3, ""));
        machine.snapper(&five());
        let four = &steps[2..];
        assert_eq!(four[0].name(), "snapper:root:4");
        for other in [
            row(4, "single", 30, ""),
            row(4, "single", 4, "").replace(r#""description":"""#, r#""description":"mine""#),
            row(4, "single", 4, "").replace(r#""subvolume":"/""#, r#""subvolume":"/home""#),
        ] {
            machine.write("rows/4", &other);
            machine.write("rows/5", &row(5, "single", 31, ""));
            machine.write("rows/6", &row(6, "single", 31, "").replace(r#""subvolume":"/""#, r#""subvolume":"/home""#));
            let error = host.remove(four, |_, _| {}, || false).unwrap_err().to_string();
            assert!(error.contains("changed in the meantime"), "{other}: {error}");
        }
        assert_eq!(machine.log("delete"), [""; 0]);
        // What it takes is no reason.
        machine.write("rows/4", &row(4, "single", 4, ""));
        let mut four = four.to_vec();
        four[0].snapshots[0].bytes = Some(7);
        assert_eq!(host.remove(&four, |_, _| {}, || false).unwrap().gone, ["snapper:root:4"]);
    }

    #[test]
    fn what_another_configuration_hides_changes_nothing_here() {
        let machine = Machine::new();
        machine.snapper(&five());
        machine.write("etc/snapper/configs/home", "");
        machine.write("stuck", "4");
        let host = machine.host();
        let steps = oldest(&host.survey(&Tool::ALL), 9);
        let done = host.remove(&steps[..1], |_, _| {}, || false).unwrap();
        assert_eq!((done.gone.as_slice(), done.problem), (&["snapper:root:1".to_owned()][..], None));
        let done = host.remove(&steps[1..], |_, _| {}, || false).unwrap();
        assert_eq!((done.gone.len(), done.left.as_slice()), (2, &["snapper:root:4".to_owned()][..]));
        assert!(done.problem.unwrap().contains("still there: snapper:root:4"));
        // Nothing answers any more: that's said, and only what was done is gone.
        machine.snapper(&five());
        machine.write("then", r#"echo 'exit 1' >"$STATE/bin/snapper""#);
        let steps = oldest(&host.survey(&Tool::ALL), 9);
        let done = host.remove(&steps, |_, _| {}, || false).unwrap();
        assert_eq!((done.gone.as_slice(), done.left.len()), (&["snapper:root:1".to_owned()][..], 3));
        assert!(done.problem.unwrap().contains("couldn't be checked"));
    }

    #[test]
    fn one_disk_is_measured_once() {
        let machine = Machine::new();
        machine.write(
            "proc/self/mountinfo",
            "86 58 0:52 /@ / rw - btrfs /dev/a rw\n87 86 0:53 /@home /home rw - btrfs /dev/a rw\n\
             88 86 0:54 / /data rw - btrfs /dev/b rw\n",
        );
        let of = |place: &str| {
            let key = Key::Snapper { config: "a".into(), number: 1 };
            Step {
                tool: Tool::Snapper,
                snapshots: vec![Snapshot::new(place.into(), Tool::Snapper, place, "1", None, key)],
            }
        };
        assert_eq!(machine.host().folders(&["/", "/data", "/home"].map(of)).len(), 2);
    }

    #[test]
    fn btrfs_says_what_can_be_written_to_when_snapper_does_not() {
        let machine = Machine::new();
        machine.snapper(&five().map(|r| r.replace(r#","read-only":true"#, "")));
        machine.program(
            "btrfs",
            r#"case "$*" in
            "property get -ts /.snapshots/1/snapshot ro") echo ro=false;;
            "property get -ts /.snapshots/4/snapshot ro") echo 'ERROR: not a btrfs filesystem' >&2; exit 1;;
            property*) echo ro=true;;
            esac"#,
        );
        let found = machine.host().survey(&[Tool::Snapper]).snapshots;
        assert!(kept(&found, "snapper:root:1").unwrap().contains("written to, so"));
        assert_eq!(kept(&found, "snapper:root:2"), None);
        assert!(kept(&found, "snapper:root:4").unwrap().contains("Nobody can tell"));
        assert_eq!(machine.log("property").len(), 5);
    }

    #[test]
    fn a_mounted_one_stays_even_when_that_happens_midway() {
        let machine = Machine::new();
        machine.snapper(&five());
        let mounted = |number: u64| {
            format!(
                "86 58 0:52 /@ / rw - btrfs /dev/made-up rw\n\
                 87 86 0:52 /@/.snapshots/{number}/snapshot /mnt rw - btrfs /dev/made-up rw\n"
            )
        };
        machine.write("proc/self/mountinfo", &mounted(1));
        let host = machine.host();
        assert!(kept(&host.survey(&Tool::ALL).snapshots, "snapper:root:1").unwrap().contains("mounted"));
        machine.write("proc/self/mountinfo", &mounted(77));
        machine.write("proc/cmdline", "quiet rootflags=noatime,subvol=@/.snapshots/1/snapshot,ro root=/dev/x\n");
        assert!(kept(&host.survey(&Tool::ALL).snapshots, "snapper:root:1").is_some());
        machine.write("proc/cmdline", "quiet rootflags=subvol=@\n");
        let steps = oldest(&host.survey(&Tool::ALL), 9);
        machine.write("mounted", &mounted(4));
        machine.write("then", r#"cp "$STATE/mounted" "$STATE/proc/self/mountinfo""#);
        let done = host.remove(&steps, |_, _| {}, || false).unwrap();
        assert_eq!(done.left, ["snapper:root:4"]);
        assert!(done.problem.unwrap().contains("mounted in the meantime"));
    }

    #[test]
    fn btrfs_knows_sizes_and_what_nobody_made() {
        let machine = Machine::new();
        machine.snapper(&five());
        machine.program(
            "btrfs",
            r#"cat <<'END'
ID 258 gen 7 cgen 7 top level 257 otime 2026-12-31 19:01:32 path @/.snapshots/1/snapshot
ID 259 gen 8 cgen 8 top level 257 otime 2026-12-31 19:01:32 path <FS_TREE>/@/.snapshots/2/snapshot
ID 263 gen 13 cgen 13 top level 256 otime 2026-12-30 19:03:49 path <FS_TREE>/my own
ID 264 gen 13 cgen 13 top level 256 otime 2026-12-30 19:03:49 path <FS_TREE>/@/var/lib/docker/btrfs/subvolumes/abc
ID 265 gen 13 cgen 13 top level 5 otime 2026-12-30 19:03:49 path <FS_TREE>/@
END"#,
        );
        let host = machine.host();
        let survey = host.survey(&Tool::ALL);
        assert_eq!((survey.space[0].bytes, survey.snapshots.len()), (None, 6));
        assert!(survey.space[0].note.as_ref().unwrap().contains("quota groups"));

        let groups = "sys/fs/btrfs/6adeb29b/qgroups";
        machine.write("sys/fs/btrfs/6adeb29b/devices/made-up", "");
        for (file, text) in [("enabled", "1\n"), ("inconsistent", "0\n"), ("mode", "qgroup\n")] {
            machine.write(&format!("{groups}/{file}"), text);
        }
        for (id, bytes) in [(258, "16384\n"), (259, "1000\n"), (263, "20\n"), (264, "7\n"), (265, "9999999\n")] {
            machine.write(&format!("{groups}/0_{id}/exclusive"), bytes);
        }
        let survey = host.survey(&Tool::ALL);
        let bytes = |id: &str| survey.snapshots.iter().find(|s| s.id == id).unwrap().bytes;
        assert_eq!((bytes("snapper:root:1"), bytes("snapper:root:3")), (Some(16384), None));
        assert_eq!(bytes("btrfs:/:/my own"), Some(20));
        assert_eq!((survey.space[0].bytes, survey.space[0].on_startup_disk), (Some(17404), true));
        assert_eq!(survey.snapshots.len(), 6);
        // Figures that are out of date, or mean something else, are none.
        for (file, text) in [("inconsistent", "1\n"), ("mode", "squota\n")] {
            let before = machine.read(&format!("{groups}/{file}"));
            machine.write(&format!("{groups}/{file}"), text);
            assert_eq!(host.survey(&Tool::ALL).space[0].bytes, None, "{file}");
            machine.write(&format!("{groups}/{file}"), &before);
        }
        let nobody = Host { is_administrator: false, ..machine.host() };
        let survey = nobody.survey(&Tool::ALL);
        assert_eq!(survey.unread[0].command.as_deref(), Some("sudo btrfs subvolume list -s -a /"));
    }

    #[test]
    fn timeshift_is_asked_again_only_to_tidy_up() {
        let machine = Machine::new();
        let settings = r#"{"do_first_run": "false", "backup_device_uuid": "x"}"#;
        machine.write("etc/timeshift/timeshift.json", settings);
        for day in ["01", "02", "03"] {
            machine.write(&format!("shots/2026-12-{day}_10-00-00"), "");
        }
        // What 24.01.1 prints with quota groups on, and when it can't.
        machine.program(
            "timeshift",
            r#"case "$*" in
            *--delete*) f="$STATE/shots/$4"
                echo "E: Error opening directory '/dev/mapper': No such file or directory"
                if [ "$4" = 2026-12-02_10-00-00 ]; then echo "E: Failed to delete snapshot subvolume: '@'"
                elif [ -s "$f" ]; then rm "$f"; echo "Removed snapshot: $4"
                else echo gone >"$f"; echo "E: Failed to destroy qgroup: '0/259'"; echo "E: Failed to remove snapshot: $4"; fi;;
            *) printf 'Device : /dev/x\n\nNum     Name                 Tags  Description  \n-----\n'
                for f in "$STATE"/shots/*; do echo "0    >  ${f##*/}  D     "; done;;
            esac"#,
        );
        let host = machine.host();
        let steps = oldest(&host.survey(&[Tool::Timeshift]), 9);
        assert_eq!(steps.len(), 2);
        let done = host.remove(&steps, |_, _| {}, || false).unwrap();
        assert_eq!(done.gone, ["timeshift:2026-12-01_10-00-00"]);
        assert!(done.problem.unwrap().ends_with("Failed to delete snapshot subvolume: '@'"));
        assert_eq!(machine.log("--delete").len(), 3);
    }

    #[test]
    fn older_and_locked_snappers_are_understood() {
        let machine = Machine::new();
        machine.snapper(&five());
        machine.write("etc/snapper/configs/home", "");
        let survey = machine.host().survey(&[Tool::Snapper]);
        assert!(survey.unread[0].why.contains("home") && !survey.unread[0].why.contains("root"), "{:?}", survey.unread);
        // Before 0.10.5.
        let old = machine
            .read("bin/snapper")
            .replace("case ", "case $* in *read-only*) echo 'Invalid column.' >&2; exit 1;; esac\ncase ");
        machine.write("bin/snapper", &old);
        assert_eq!(machine.host().survey(&[Tool::Snapper]).snapshots.len(), 5);
        // The home folder's drive is unplugged.
        machine.program(
            "snapper",
            r#"case $* in *"-c root"*) printf '{"root":[]}';; *) echo 'IO error.' >&2; exit 1;; esac"#,
        );
        let survey = machine.host().survey(&[Tool::Snapper]);
        assert_eq!((survey.unread.len(), survey.unread[0].why.as_str()), (1, "home: IO error."));
        assert_eq!(survey.unread[0].command.as_deref(), Some("sudo snapper -c home list"));
        machine.program("snapper", "echo 'No permissions.' >&2; exit 1");
        let survey = machine.host().survey(&[Tool::Snapper]);
        assert_eq!(survey.unread.len(), 2);
        assert_eq!(survey.unread[1].why, "root: No permissions.");
        assert_eq!(survey.unread[1].command.as_deref(), Some("sudo snapper -c root list"));
    }

    #[test]
    fn tools_that_were_never_set_up_are_not_run() {
        let machine = Machine::new();
        for tool in ["snapper", "timeshift", "zfs", "btrfs"] {
            machine.program(tool, "exit 1");
        }
        machine.write("proc/self/mountinfo", "86 58 0:52 / / rw - ext4 /dev/made-up rw\n");
        machine.write("proc/filesystems", "nodev\tproc\n\text4\n");
        machine.write("etc/timeshift/timeshift.json", r#"{"do_first_run": "true", "backup_device_uuid": ""}"#);
        assert_eq!(machine.host().survey(&Tool::ALL), Survey::default());
        assert_eq!(machine.read("log"), "");
        machine.write("etc/timeshift/timeshift.json", r#"{"do_first_run": "false", "backup_device_uuid": "x"}"#);
        let nobody = Host { is_administrator: false, ..machine.host() };
        assert_eq!(nobody.survey(&Tool::ALL).unread[0].command.as_deref(), Some("sudo timeshift --list"));
        assert_eq!(machine.read("log"), "");
        assert_eq!(machine.host().survey(&Tool::ALL).unread.len(), 1);
    }
}

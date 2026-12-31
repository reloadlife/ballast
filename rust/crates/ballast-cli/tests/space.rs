//! The commands that say where the space is, against a home folder of their
//! own. Linux only, as in `clean.rs`.
#![cfg(target_os = "linux")]

mod common;

use std::path::Path;
use std::process::Command;

use serde_json::Value;

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        let home = Self(tempfile::tempdir().unwrap());
        common::scan_only(home.0.path());
        home
    }

    fn command(&self, line: &[&str]) -> std::process::Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ballast"));
        command.args(line).env("HOME", self.0.path()).env("BALLAST_DATA_DIR", self.0.path().join("data"));
        command.env_remove("XDG_DATA_HOME").output().unwrap()
    }

    fn run(&self, line: &[&str]) -> (Value, bool) {
        let output = self.command(&[line, &["--json"]].concat());
        let text = String::from_utf8(output.stdout).unwrap();
        (serde_json::from_str(&text).unwrap_or_else(|e| panic!("{line:?}: {e}: {text}")), output.status.success())
    }

    fn write(&self, path: &str, bytes: usize, fill: u8) -> String {
        let path = self.0.path().canonicalize().unwrap().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![fill; bytes]).unwrap();
        path.to_str().unwrap().to_owned()
    }
}

#[test]
fn says_where_the_space_is() {
    let home = Home::new();
    let film = home.write("Movies/film.mov", 51_000_000, 1);
    let copy = home.write("Downloads/film.mov", 51_000_000, 1);
    let other = home.write("Downloads/other.iso", 51_000_000, 2);
    let build = home.write("projects/app/node_modules/a", 5_000_000, 3);
    home.write("projects/app/package.json", 2, b'x');
    let folder = |file: &str| Path::new(file).parent().unwrap().to_str().unwrap().to_owned();
    assert!(home.run(&["large"]).0["error"].as_str().unwrap().contains("ballast scan"));
    assert!(home.run(&["scan"]).1);

    let (large, _) = home.run(&["large", "--limit", "100000"]);
    let files = large["files"].as_array().unwrap();
    for path in [&film, &copy, &other] {
        assert!(files.iter().any(|f| f["path"] == **path), "{path}");
    }
    let (archives, _) = home.run(&["large", "--kind", "archive", "--limit", "100000"]);
    assert!(archives.to_string().contains(&other) && !archives.to_string().contains(&film));

    let (found, _) = home.run(&["search", "node_modules", "--limit", "100000"]);
    assert!(found["folders"].as_array().unwrap().iter().any(|f| f["path"] == *folder(&build)));
    let (overview, _) = home.run(&["overview"]);
    assert_eq!(overview["home_folders"][0]["path"], *folder(&copy));
    assert!(home.run(&["hotspots", "--min", "1"]).1);
    assert!(home.run(&["disks"]).0["disks"][0]["has_index"].as_bool().unwrap());
    assert!(!home.run(&["folder", "--drive", "no such drive"]).1);

    let (duplicates, _) = home.run(&["duplicates"]);
    let sets = duplicates["sets"].as_array().unwrap();
    let set = sets.iter().find(|s| s.to_string().contains(&film)).expect("found");
    let copies = set["copies"].as_array().unwrap();
    assert_eq!((copies.len(), &copies[1]["path"], &copies[1]["keep"]), (2, &copy.as_str().into(), &false.into()));
    // Only a person removes copies, and this isn't one.
    let refused = home.command(&["duplicates", "--review"]);
    assert!(!refused.status.success() && String::from_utf8_lossy(&refused.stderr).contains("person"));
    assert!(Path::new(&copy).exists());

    // The first day has nothing to compare with, but it's recorded.
    let (grew, _) = home.run(&["grew"]);
    assert_eq!((&grew["days_recorded"], grew["grew"].as_array().unwrap().len()), (&1.into(), 0));
    assert!(home.run(&["grew", "--since", "week"]).0["error"].as_str().unwrap().contains("nothing yet"));
}

#[test]
fn measures_and_exports() {
    let home = Home::new();
    let build = home.write("projects/app/node_modules/a", 5_000_000, 3);
    home.write("projects/app/package.json", 2, b'x');
    let build = Path::new(&build).parent().unwrap().to_str().unwrap();
    assert!(home.run(&["scan"]).1);

    let item = || {
        let (list, _) = home.run(&["list", "--limit", "100000"]);
        list["items"].as_array().unwrap().iter().find(|i| i["path"] == *build).cloned().expect("listed")
    };
    assert_eq!(item().get("frees_at_least"), None);
    let (measured, _) = home.run(&["measure", build]);
    // Where the disk can't tell what's shared, it says 0 rather than guess.
    assert!(measured["items"][0]["frees_at_least"].is_i64(), "{measured}");
    assert_eq!(item()["frees_at_least"], measured["items"][0]["frees_at_least"]);
    assert!(!home.run(&["measure", "/nope"]).1);

    let projects = Path::new(build).ancestors().nth(2).unwrap().to_str().unwrap();
    let csv = String::from_utf8(home.command(&["export", projects]).stdout).unwrap();
    assert!(csv.starts_with("path,name,bytes,size,share,last_modified,locked\r\n"));
    assert!(csv.contains(&format!("{projects}/app,app,")));
    let file = home.0.path().join("list.json");
    let line = ["export", projects, "--output", file.to_str().unwrap()];
    assert_eq!(home.run(&line).0["folders"], 1);
    let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved[0]["name"], "app");
    assert!(home.run(&line).0["error"].as_str().unwrap().contains("exists already"));
}

/// Kept in a cache, the last copy would go with the next cleanup.
#[test]
fn a_copy_that_cleaning_would_take_is_never_the_one_to_keep() {
    let home = Home::new();
    home.write("projects/app/Cargo.toml", 2, b'x');
    let cached = home.write(".cache/foo/film.mov", 53_000_000, 5);
    let built = home.write("projects/app/target/release/bundle/film.mov", 53_000_000, 5);
    let only_cached = [home.write(".cache/foo/a.bin", 54_000_000, 6), home.write(".cache/bar/a.bin", 54_000_000, 6)];
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let download = home.write("Downloads/film.mov", 53_000_000, 5);
    assert!(home.run(&["scan"]).1);
    let (duplicates, _) = home.run(&["duplicates"]);
    let set = |path: &str| {
        let sets = duplicates["sets"].as_array().unwrap();
        let set = sets.iter().find(|s| s.to_string().contains(path)).unwrap_or_else(|| panic!("{path}: {duplicates}"));
        let kept: Vec<&str> = set["copies"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["keep"] == true)
            .map(|c| c["path"].as_str().unwrap())
            .collect();
        (kept, set["copies"].as_array().unwrap().len())
    };
    assert_eq!(set(&cached), (vec![download.as_str()], 3), "not {built} either");
    assert_eq!(set(&only_cached[0]), (vec![], 2), "nothing is offered when every copy is in such a place");
}

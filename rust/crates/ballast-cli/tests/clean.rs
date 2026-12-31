//! The real binary against a home folder of its own: scan, list, clean, undo.
//! Linux only, where a scan needs no permission and Trash follows `$HOME`.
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

    fn run(&self, line: &[&str]) -> (Value, bool) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ballast"));
        command.arg("--json").args(line).env("HOME", self.0.path()).env("BALLAST_DATA_DIR", self.0.path().join("data"));
        command.env_remove("XDG_DATA_HOME");
        let output = command.output().unwrap();
        let answer = serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{line:?}: {e}: {output:?}"));
        (answer, output.status.success())
    }

    fn write(&self, path: &str, bytes: usize) -> String {
        let path = self.0.path().canonicalize().unwrap().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![7; bytes]).unwrap();
        path.parent().unwrap().to_str().unwrap().to_owned()
    }
}

#[test]
fn scans_lists_cleans_and_puts_back() {
    let home = Home::new();
    assert_eq!(
        home.run(&["list"]),
        (serde_json::json!({"error": "The disk hasn't been scanned yet. Run `ballast scan` first."}), false)
    );
    home.write("projects/app/package.json", 2);
    let build = home.write("projects/app/node_modules/a", 5_000_000);
    let keys = home.write(".ssh/id", 10);
    assert!(home.run(&["scan"]).1);

    let (list, _) = home.run(&["list", "--limit", "1000"]);
    let item = list["items"].as_array().unwrap().iter().find(|i| i["path"] == *build).expect("listed");
    assert_eq!((&item["verdict"], &item["can_clean"]), (&"safe".into(), &true.into()));

    let (preview, _) = home.run(&["clean", &build, &keys]);
    assert_eq!((&preview["preview"], preview["items"].as_array().unwrap().len()), (&true.into(), 1));
    assert_eq!(preview["refused"][0]["path"], *keys);
    assert!(Path::new(&build).exists(), "a preview changes nothing");

    let (cleaned, _) = home.run(&["clean", "--yes", &build]);
    assert_eq!(cleaned["items"][0]["path"], *build);
    assert!(!Path::new(&build).exists());
    let (list, _) = home.run(&["list", "--limit", "1000"]);
    assert!(!list.to_string().contains(&format!("\"{build}\"")), "the index knows");

    assert_eq!(home.run(&["undo"]).0["restored"][0], *build);
    assert!(Path::new(&build).join("a").exists());
    assert!(!home.run(&["undo"]).1, "only once");
}

#[test]
fn looks_into_places_the_list_leaves_out() {
    let home = Home::new();
    let folder = home.write("Downloads/Tool_1.0_amd64.deb", 11 << 20);
    home.write("Downloads/notes.deb", 10);
    assert!(home.run(&["scan"]).1);

    let (found, _) = home.run(&["installers"]);
    let found = found["installers"].as_array().unwrap().clone();
    assert_eq!((found.len(), &found[0]["path"]), (1, &format!("{folder}/Tool_1.0_amd64.deb").into()));
    assert_eq!((&found[0]["verdict"], &found[0]["mounted"]), (&"safe".into(), &false.into()));

    assert_eq!(home.run(&["media"]), (serde_json::json!({"places": []}), true));
    let (system, ok) = home.run(&["system-data"]);
    assert!(ok && system["total"].is_i64() && system["folders"].is_array(), "{system}");
    assert!(home.run(&["open-deleted"]).0["programs"].is_array());
}

#[test]
fn what_takes_a_person_is_refused_without_one() {
    let home = Home::new();
    let folder = home.write("Downloads/Tool_1.0_amd64.deb", 11 << 20);
    assert!(home.run(&["scan"]).1);
    for line in [&["installers", "--review"][..], &["media", "--review"], &["clean", "--review", &folder]] {
        let (answer, ok) = home.run(line);
        assert!(!ok && answer["error"].as_str().unwrap().contains("person's decision"), "{line:?}: {answer}");
    }
    let (answer, ok) = home.run(&["apps", "--all"]);
    assert!(ok && answer["apps"].is_array() && answer["without_record"].is_number(), "{answer}");
    let (answer, ok) = home.run(&["uninstall", "Slack"]);
    assert!(!ok && answer["error"].as_str().unwrap().contains("person's decision"), "{answer}");
    assert!(Path::new(&folder).join("Tool_1.0_amd64.deb").exists());
}

/// Protected folders stay protected wherever the environment says Ballast's
/// data is.
#[test]
fn moving_the_data_lifts_no_protection() {
    let home = Home::new();
    home.write("projects/app/package.json", 2);
    let build = home.write("projects/app/node_modules/a", 5_000_000);
    let folder = home.0.path().join(".local/share/ballast");
    std::fs::create_dir_all(&folder).unwrap();
    let settings = serde_json::json!({
        "protectedFolders": [Path::new(&build).parent().unwrap()],
        "excludedFolders": common::everything_but(home.0.path()),
    });
    std::fs::write(folder.join("settings.json"), settings.to_string()).unwrap();
    for elsewhere in [None, Some(home.0.path().join("elsewhere"))] {
        let run = |line: &[&str]| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_ballast"));
            command.arg("--json").args(line).env("HOME", home.0.path()).env_remove("BALLAST_DATA_DIR");
            match &elsewhere {
                Some(folder) => command.env("XDG_DATA_HOME", folder),
                None => command.env_remove("XDG_DATA_HOME"),
            };
            String::from_utf8(command.output().unwrap().stdout).unwrap()
        };
        run(&["scan"]);
        let answer = run(&["clean", "--yes", &build]);
        assert!(answer.contains("protected"), "{answer}");
        assert!(Path::new(&build).exists());
    }
}

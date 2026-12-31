//! Projects and worktrees through the real binary, in a home folder of its
//! own. Linux only, where a scan needs no permission.
#![cfg(target_os = "linux")]

mod common;

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

struct Home(tempfile::TempDir);

impl Home {
    fn path(&self, path: &str) -> PathBuf {
        self.0.path().canonicalize().unwrap().join(path)
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command.env("HOME", self.path("")).env("BALLAST_DATA_DIR", self.path("data"));
        command.env("GIT_CONFIG_NOSYSTEM", "1").env_remove("XDG_DATA_HOME").env_remove("GIT_CONFIG_GLOBAL");
        command
    }

    fn run(&self, line: &[&str]) -> (Value, bool) {
        let output = self.command(env!("CARGO_BIN_EXE_ballast")).arg("--json").args(line).output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        (serde_json::from_str(&text).unwrap_or_else(|e| panic!("{line:?}: {e}: {text}")), output.status.success())
    }

    fn git(&self, folder: &str, line: &[&str]) {
        let mut command = self.command("git");
        command.arg("-C").arg(self.path(folder)).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(line);
        assert!(command.output().unwrap().status.success(), "{line:?}");
    }

    fn write(&self, path: &str, bytes: usize) {
        let path = self.path(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![b' '; bytes]).unwrap();
    }
}

#[test]
fn shows_projects_and_worktrees_and_leaves_removing_to_a_person() {
    // Not in a hidden folder: repositories there are tools' own.
    let home = Home(tempfile::Builder::new().prefix("ballast").tempdir().unwrap());
    common::scan_only(home.0.path());
    home.write("code/app/package.json", 2);
    home.write("code/app/node_modules/a", 3_000_000);
    home.write("code/app/.gitignore", 0);
    std::fs::write(home.path("code/app/.gitignore"), "node_modules/\n").unwrap();
    home.git("code/app", &["init", "-q"]);
    home.git("code/app", &["add", "."]);
    home.git("code/app", &["commit", "-q", "-m", "x"]);
    let side = home.path("code/side");
    home.git("code/app", &["worktree", "add", "-q", "-b", "side", side.to_str().unwrap()]);
    home.write("code/side/notes", 10);
    assert!(home.run(&["scan"]).1);

    let (projects, _) = home.run(&["projects", "--limit", "100000"]);
    let main = home.path("code/app");
    // The whole machine was scanned, so others' projects are there too.
    let app = projects["projects"].as_array().unwrap().iter().find(|p| p["path"] == *main.to_str().unwrap()).unwrap();
    assert_eq!(app["worktrees"], 1);
    assert_eq!(app["build_folders"][0]["kind"], "nodeModules");

    let (list, _) = home.run(&["worktrees"]);
    let app = list["repositories"].as_array().unwrap().iter().find(|r| r["path"] == *main.to_str().unwrap()).unwrap();
    let row = &app["worktrees"][1];
    assert_eq!((&row["branch"], &row["can_remove"]), (&"side".into(), &false.into()));
    assert!(row["reason"].as_str().unwrap().contains("untracked") && row["unpushed"].is_string());

    std::fs::remove_file(home.path("code/side/notes")).unwrap();
    let (list, _) = home.run(&["worktrees", home.path("code/app").to_str().unwrap()]);
    assert_eq!(list["repositories"][0]["worktrees"][1]["can_remove"], true);
    let (refused, succeeded) = home.run(&["worktrees", "remove", side.to_str().unwrap()]);
    assert!(!succeeded && refused["error"].as_str().unwrap().contains("a person's decision"));
    assert!(side.exists());
}

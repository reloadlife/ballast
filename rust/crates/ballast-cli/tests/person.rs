//! What a person answers at a terminal, typed into the real binary through a
//! pseudo-terminal, in a home folder of its own.
#![cfg(unix)]

mod common;
#[cfg(target_os = "linux")]
#[path = "common/phone.rs"]
mod phone;

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
use std::path::Path;
use std::process::{Command, Stdio};
use std::ptr::null_mut;

struct Home {
    _dir: tempfile::TempDir,
    path: String,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("ballast-test-").tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().to_str().unwrap().to_owned();
        Self { _dir: dir, path }
    }

    fn write(&self, path: &str, bytes: &[u8]) -> String {
        let path = format!("{}/{path}", self.path);
        std::fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn command(&self, line: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ballast"));
        command.args(line).env("HOME", &self.path).env("BALLAST_DATA_DIR", format!("{}/data", self.path));
        command.env_remove("XDG_DATA_HOME");
        // This can be an agent running the tests. They play a person's part
        // here, with nothing but made-up files.
        for agent in [
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CODEX_SANDBOX",
            "CODEX_CI",
            "CURSOR_AGENT",
            "GEMINI_CLI",
            "AI_AGENT",
        ] {
            command.env_remove(agent);
        }
        command
    }

    /// Runs it with `answers` typed in, and returns what the terminal showed.
    fn answer(&self, line: &[&str], answers: &str) -> String {
        self.answer_to(&mut self.command(line), answers)
    }

    fn answer_to(&self, command: &mut Command, answers: &str) -> String {
        let (mut ours, mut theirs) = (0, 0);
        // SAFETY: both numbers are filled in, and each belongs to one `File`.
        let (mut ours, theirs) = unsafe {
            assert_eq!(libc::openpty(&mut ours, &mut theirs, null_mut(), null_mut(), null_mut()), 0);
            (File::from_raw_fd(ours), File::from_raw_fd(theirs))
        };
        let end = || Stdio::from(theirs.try_clone().unwrap());
        let mut child = command.stdin(end()).stdout(end()).stderr(end()).spawn().unwrap();
        // The command would keep the other side open.
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // Then Control-D, so a question too many ends instead of waiting.
        ours.write_all(format!("{answers}\n\u{4}").as_bytes()).unwrap();
        // Read while it runs: a terminal holds little.
        let reader = std::thread::spawn(move || {
            let (mut text, mut buffer) = (Vec::new(), [0; 4096]);
            // Linux ends a closed terminal with an error.
            while let Ok(count) = ours.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                text.extend(&buffer[..count]);
            }
            String::from_utf8_lossy(&text).into_owned()
        });
        child.wait().unwrap();
        // The last of the terminal's other side.
        drop(theirs);
        reader.join().unwrap()
    }
}

#[test]
fn only_a_yes_moves_an_installer_to_the_trash() {
    let home = Home::new();
    let name = if cfg!(target_os = "macos") { "Ballast Made Up.pkg" } else { "ballast-made-up.deb" };
    let file = home.write(&format!("Downloads/{name}"), &vec![7; 11 << 20]);
    for no in ["n", "", "yes please", name] {
        let shown = home.answer(&["installers", "--review"], no);
        assert!(shown.contains("Move it to the Trash?") && shown.contains("Nothing was changed."), "{no}: {shown}");
        assert!(Path::new(&file).exists(), "{no}");
    }
    let shown = home.answer(&["installers", "--review"], "y");
    assert!(shown.contains(": done") && !Path::new(&file).exists(), "{shown}");
    assert!(home.answer(&["put-back"], "n").contains("Nothing was changed."));
    let shown = home.answer(&["put-back"], "yes");
    assert!(shown.contains("put back") && Path::new(&file).exists(), "{shown}");
}

/// Only Linux can scan without being given access first.
#[cfg(target_os = "linux")]
#[test]
fn what_cannot_be_undone_takes_its_name() {
    let home = Home::new();
    home.write("projects/app/package.json", b"{}");
    let file = home.write("projects/app/node_modules/a", &vec![7; 2 << 20]);
    let folder = Path::new(&file).parent().unwrap().to_str().unwrap();
    common::scan_only(Path::new(&home.path));
    assert!(home.command(&["--json", "scan"]).output().unwrap().status.success());
    let line = ["clean", "--review", "--permanently", folder];
    for wrong in ["y", "yes", "", "node_module", "Node_Modules"] {
        let shown = home.answer(&line, wrong);
        assert!(shown.contains("can't be undone") && shown.contains("Nothing was changed."), "{wrong}: {shown}");
        assert!(Path::new(&file).exists(), "{wrong}");
    }
    let shown = home.answer(&line, "node_modules");
    assert!(shown.contains(": done") && !Path::new(folder).exists(), "{shown}");
}

/// Through a stand-in for GVfs, with a phone that's a folder.
#[cfg(target_os = "linux")]
#[test]
fn photos_leave_a_phone_only_after_the_word_and_a_whole_copy() {
    let (home, phone) = (Home::new(), phone::Phone::new());
    let out = phone.dir.path().join("out");
    let run = |line: &[&str], answers: &str| {
        home.answer_to(home.command(&[&["phone"], line].concat()).envs(phone.environment()), answers)
    };
    let photo = "phone/Internal/DCIM/Camera/PXL_1.jpg";
    let video = "phone/Internal/DCIM/Camera/PXL_2.mp4";
    let copy = ["copy", out.to_str().unwrap(), "--name", "PXL_1.jpg", "--then-delete"];
    for wrong in ["y", "yes", "Delete", ""] {
        let shown = run(&copy, wrong);
        assert!(shown.contains("can't be undone") && shown.contains("Nothing was changed."), "{wrong}: {shown}");
        assert!(phone.has(photo) && !phone.has("out/PXL_1 (2).jpg"), "{wrong}");
    }
    let shown = run(&copy, "delete");
    assert!(shown.contains("Deleted 1 from the phone"), "{shown}");
    assert!(!phone.has(photo) && phone.has("out/PXL_1 (2).jpg") && phone.has(video));
    // Its size and date were asked again right before.
    let asked = phone.asked();
    let removed = asked.iter().position(|a| a.starts_with("remove")).unwrap();
    assert!(asked[removed - 1].starts_with("info"), "{asked:#?}");

    assert!(run(&["delete", "--name", "PXL_2.mp4"], "y").contains("Nothing was changed.") && phone.has(video));
    let shown = run(&["delete", "--name", "PXL_2.mp4"], "delete");
    assert!(shown.contains("Deleted 1") && !phone.has(video), "{shown}");
}

#[cfg(target_os = "macos")]
#[test]
fn an_app_goes_with_its_data_only_when_someone_says_so() {
    let home = Home::new();
    let id = "dev.mamad.ballast-test-made-up";
    let info =
        format!("<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string></dict></plist>");
    let app = "Applications/Ballast Made Up.app";
    let info = home.write(&format!("{app}/Contents/Info.plist"), info.as_bytes());
    let data = home.write(&format!("Library/Caches/{id}/a"), b"x");
    let there = || (Path::new(&info).exists(), Path::new(&data).exists());

    let shown = home.answer(&["uninstall", "Ballast Made"], "y");
    assert!(shown.contains("No app that can be removed is called"), "{shown}");
    let shown = home.answer(&["uninstall", "Ballast Made Up"], "n");
    assert!(shown.contains(id) && shown.contains("Nothing was changed."), "{shown}");
    assert_eq!(there(), (true, true));

    let shown = home.answer(&["uninstall", "ballast made up"], "y");
    assert_eq!(there(), (false, false), "{shown}");
    let shown = home.answer(&["put-back"], "y");
    assert_eq!(there(), (true, true), "{shown}");
}

#[test]
fn macos_only_commands_say_so_or_need_a_person() {
    let home = Home::new();
    for line in [&["thin-snapshots"][..], &["eject", "/nowhere/ballast.dmg"]] {
        let output = home.command(line).stdin(Stdio::null()).output().unwrap();
        let expected = if cfg!(target_os = "macos") { "person's decision" } else { "macOS" };
        let shown = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!output.status.success() && shown.contains(expected), "{line:?}: {shown}");
    }
    #[cfg(target_os = "macos")]
    {
        assert!(home.answer(&["eject", "/nowhere/ballast.dmg"], "y").contains("isn't mounted"));
        // Either there are none, or a wrong word leaves them.
        let shown = home.answer(&["thin-snapshots"], "y");
        assert!(shown.contains("Nothing was changed.") || shown.contains("keeps no local snapshots"), "{shown}");
    }
}

#[test]
fn a_worktree_goes_once_its_name_is_typed() {
    let home = Home::new();
    let main = home.write("code/app/file", b"x");
    let main = Path::new(&main).parent().unwrap().to_str().unwrap();
    let side = format!("{}/code/side", home.path);
    let git = |line: &[&str]| {
        let mut command = Command::new("git");
        command
            .args(["-C", main, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(line);
        assert!(command.env("HOME", &home.path).output().unwrap().status.success(), "{line:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "x"]);
    git(&["worktree", "add", "-q", "-b", "side", &side]);
    for not_it in ["", "y", "app"] {
        let shown = home.answer(&["worktrees", "remove", &side], not_it);
        assert!(shown.contains("aren't on any remote") || shown.contains("isn't on any remote"), "{shown}");
        assert!(shown.contains("Nothing was changed") && Path::new(&side).exists(), "{shown}");
    }
    let shown = home.answer(&["worktrees", "remove", &side], "side");
    assert!(shown.contains("Worktree removed") && !Path::new(&side).exists(), "{shown}");
    git(&["rev-parse", "--verify", "side"]);
}

/// Nothing goes online here: every answer is no, or nobody's.
#[test]
fn package_names_stay_here_until_someone_says_yes() {
    let home = Home::new();
    home.write("projects/app/requirements.txt", b"ballast-made-up==1.0\n");
    let line = ["health", "--vulnerabilities", "--send-package-names"];
    let alone = home.command(&line).env("HTTPS_PROXY", "http://127.0.0.1:9").stdin(Stdio::null()).output().unwrap();
    assert!(!alone.status.success() && String::from_utf8_lossy(&alone.stderr).contains("a person's decision"));
    let mut agent = home.command(&line);
    agent.env("HTTPS_PROXY", "http://127.0.0.1:9").env("AI_AGENT", "1");
    let agent = agent.stdin(Stdio::null()).output().unwrap();
    assert!(!agent.status.success() && String::from_utf8_lossy(&agent.stderr).contains("AI agent"));
    for answer in ["", "n", "all of them"] {
        let shown = home.answer(&line, answer);
        assert!(
            shown.contains("PyPI") && shown.contains("to osv.dev?") && shown.contains("Nothing was sent"),
            "{shown}"
        );
    }
}

/// Only Linux can scan without being given access first.
#[cfg(target_os = "linux")]
#[test]
fn undo_puts_back_the_last_cleanup_whoever_made_it() {
    let home = Home::new();
    home.write("projects/app/package.json", b"{}");
    let build = home.write("projects/app/node_modules/a", &vec![7; 2 << 20]);
    let download = home.write("Downloads/ballast-made-up.deb", &vec![7; 11 << 20]);
    let is_there = |path: &str| Path::new(path).exists();
    common::scan_only(Path::new(&home.path));
    let run = |line: &[&str]| home.command(line).stdin(Stdio::null()).output().unwrap().status.success();
    assert!(run(&["scan"]) && run(&["clean", "--yes", Path::new(&build).parent().unwrap().to_str().unwrap()]));
    home.answer(&["installers", "--review"], "y");
    assert!(!is_there(&build) && !is_there(&download));
    // A person means the last there was, and an agent its own.
    let shown = home.answer(&["undo"], "");
    assert!(!is_there(&build) && is_there(&download), "{shown}");
    home.answer(&["installers", "--review"], "y");
    assert!(run(&["undo"]) && is_there(&build) && !is_there(&download));
    assert!(!run(&["undo"]), "nothing of an agent's is left");
}

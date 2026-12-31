//! What a person answers at a terminal, typed into the real binary through a
//! pseudo-terminal, in a home folder of its own.
#![cfg(unix)]

mod common;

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
        self.answer_with(line, answers, |_| {})
    }

    fn answer_with(&self, line: &[&str], answers: &str, change: impl FnOnce(&mut Command)) -> String {
        let (mut ours, mut theirs) = (0, 0);
        // SAFETY: both numbers are filled in, and each belongs to one `File`.
        let (mut ours, theirs) = unsafe {
            assert_eq!(libc::openpty(&mut ours, &mut theirs, null_mut(), null_mut(), null_mut()), 0);
            (File::from_raw_fd(ours), File::from_raw_fd(theirs))
        };
        let end = || Stdio::from(theirs.try_clone().unwrap());
        let mut command = self.command(line);
        change(&mut command);
        let mut child = command.stdin(end()).stdout(end()).stderr(end()).spawn().unwrap();
        // It keeps the terminal open for as long as it's there.
        drop(command);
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

/// Flatpak needs no administrator, so all of it can be played through: a
/// stand-in lists, previews and removes a made-up app.
#[cfg(target_os = "linux")]
#[test]
fn an_uninstalled_flatpak_leaves_its_data_to_a_second_question() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new();
    let id = "dev.mamad.BallastMadeUp";
    let data = home.write(&format!(".var/app/{id}/config/settings"), b"x");
    let app = format!("flatpak/app/{id}/x86_64/stable");
    let desktop = format!("{app}/active/export/share/applications/{id}.desktop");
    home.write(&desktop, b"[Desktop Entry]\nType=Application\nName=Ballast Made Up\nExec=x\n");
    let script = format!(
        r#"#!/bin/sh
echo "$*" >> "$HOME/calls"
[ -e "$HOME/{app}" ] || exit 0
case "$*" in
list*) printf '{id}\t1.0\t5.0 MB\tuser\t{id}/x86_64/stable\n';;
*--assumeyes*) rm -r "$HOME/flatpak/app/{id}";;
uninstall*) printf ' 1.\t   \t{id}\tstable\tr\nProceed? [Y/n]: n\n'; exit 1;;
esac
"#
    );
    let tool = home.write("bin/flatpak", script.as_bytes());
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let there = || (Path::new(&format!("{}/{app}", home.path)).exists(), Path::new(&data).exists());
    let answer = |line: &[&str], answers: &str| {
        home.answer_with(line, answers, |command| {
            let path = std::env::var("PATH").unwrap();
            // Without TERM, as on a build machine, the login shell's PATH counts.
            command.env("PATH", format!("{}/bin:{path}", home.path)).env("TERM", "xterm");
            command.env("FLATPAK_USER_DIR", format!("{}/flatpak", home.path));
        })
    };

    for no in ["", "y", "Ballast Made Up"] {
        let shown = answer(&["uninstall", "ballast made up"], no);
        assert!(shown.contains("removed for good") && shown.contains("Nothing was changed."), "{no}: {shown}");
        assert_eq!(there(), (true, true), "{no}");
    }
    let calls = std::fs::read_to_string(format!("{}/calls", home.path)).unwrap();
    assert!(!calls.contains("--assumeyes"), "{calls}");

    let shown = answer(&["uninstall", id], &format!("{id}\ny"));
    assert!(shown.contains("is uninstalled") && shown.contains("Move it to the Trash?"), "{shown}");
    assert_eq!(there(), (false, false), "{shown}");
    let shown = home.answer(&["put-back"], "y");
    assert_eq!(there(), (false, true), "{shown}");
}

/// Whatever is installed here: nothing gets as far as a question.
#[cfg(not(target_os = "macos"))]
#[test]
fn nobody_uninstalls_without_a_person() {
    let home = Home::new();
    let output = home.command(&["uninstall", "bash"]).stdin(Stdio::null()).output().unwrap();
    assert!(!output.status.success() && String::from_utf8_lossy(&output.stderr).contains("a person's decision"));
    let mut agent = home.command(&["uninstall", "bash"]);
    let output = agent.env("AI_AGENT", "1").stdin(Stdio::null()).output().unwrap();
    assert!(!output.status.success() && String::from_utf8_lossy(&output.stderr).contains("AI agent"));
    let listed = home.command(&["--json", "apps", "--all"]).output().unwrap();
    assert!(listed.status.success(), "{listed:?}");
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

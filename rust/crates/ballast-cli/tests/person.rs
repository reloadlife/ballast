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

    // Mounted by a file manager, so it's mounted again after.
    std::fs::write(phone.dir.path().join("mounted"), "").unwrap();
    std::fs::write(phone.dir.path().join("in-use"), "").unwrap();
    assert!(run(&["delete", "--name", "PXL_2.mp4"], "y").contains("Nothing was changed.") && phone.has(video));
    let shown = run(&["delete", "--name", "PXL_2.mp4"], "delete");
    assert!(shown.contains("Nothing was deleted") && shown.contains("Another program"), "{shown}");
    assert!(phone.has(video));
    std::fs::remove_file(phone.dir.path().join("in-use")).unwrap();
    let shown = run(&["delete", "--name", "PXL_2.mp4"], "delete");
    assert!(shown.contains("Deleted 1") && !phone.has(video) && phone.has("mounted"), "{shown}");
}

/// GVfs still says what the photo was before.
#[cfg(target_os = "linux")]
#[test]
fn a_photo_cropped_while_the_rest_is_copied_stays() {
    let (home, phone) = (Home::new(), phone::Phone::new());
    std::fs::write(phone.dir.path().join("crops"), "").unwrap();
    let out = phone.dir.path().join("out");
    let line = ["phone", "copy", out.to_str().unwrap(), "--group", "all", "--then-delete"];
    let shown = home.answer_to(home.command(&line).envs(phone.environment()), "delete");
    assert!(shown.contains("Copied 2") && shown.contains("PXL_1.jpg changed"), "{shown}");
    assert!(phone.has("phone/Internal/DCIM/Camera/PXL_1.jpg") && !phone.has("phone/Internal/DCIM/Camera/PXL_2.mp4"));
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
        let mut command = home.command(line);
        let path = std::env::var("PATH").unwrap();
        // Without TERM, as on a build machine, the login shell's PATH counts.
        command.env("PATH", format!("{}/bin:{path}", home.path)).env("TERM", "xterm");
        command.env("FLATPAK_USER_DIR", format!("{}/flatpak", home.path));
        home.answer_to(&mut command, answers)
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

#[test]
fn snapshots_go_only_when_a_person_says_so() {
    let home = Home::new();
    let line = ["snapshots", "remove", "--oldest", "1"];
    let alone = home.command(&line).stdin(Stdio::null()).output().unwrap();
    let shown = String::from_utf8_lossy(&alone.stderr).into_owned();
    let expected = if cfg!(target_os = "macos") { "thin-snapshots" } else { "person's decision" };
    assert!(!alone.status.success() && shown.contains(expected), "{shown}");
    let mut agent = home.command(&line);
    let agent = agent.env("AI_AGENT", "1").stdin(Stdio::null()).output().unwrap();
    assert!(!agent.status.success());
    // As run0 leaves it, and then as sudo does.
    #[cfg(target_os = "linux")]
    {
        let shown = home.answer_to(home.command(&line).env_remove("SUDO_COMMAND").env("SUDO_UID", "1000"), "n");
        assert!(shown.contains("run0 hides who started it"), "{shown}");
        let shown = home.answer_to(home.command(&line).env("SUDO_COMMAND", "x").env("SUDO_UID", "1000"), "");
        assert!(!shown.contains("run0"), "{shown}");
    }
    for both in [
        &["snapshots", "remove"][..],
        &["snapshots", "remove", "--oldest", "0"],
        &["snapshots", "remove", "a", "--oldest", "1"],
    ] {
        assert!(!home.command(both).stdin(Stdio::null()).output().unwrap().status.success(), "{both:?}");
    }
    #[cfg(target_os = "linux")]
    {
        let list = home.command(&["--json", "snapshots"]).output().unwrap();
        let list: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
        assert!(list["snapshots"].is_array() && list["unread"].is_array(), "{list}");
        let shown = home.answer(&["snapshots", "remove", "snapper:nobody:1"], "y");
        assert!(shown.contains("There's no snapshot snapper:nobody:1"), "{shown}");
    }
}

/// With the real tools, on disk images made for it. They add a configuration
/// to Snapper and a pool to ZFS, so this is for machines that are thrown
/// away, as administrator: `person --ignored _real_`.
#[cfg(target_os = "linux")]
mod real_snapshots {
    use super::*;

    fn run(program: &str, line: &[&str]) -> String {
        let output = Command::new(program).args(line).env("LC_ALL", "C").output().unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{program} {line:?}: {errors}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// Undone in the end, whatever happens in between.
    struct Undo(Vec<(&'static str, Vec<String>)>);

    impl Drop for Undo {
        fn drop(&mut self) {
            for (program, line) in self.0.drain(..).rev() {
                let _ = Command::new(program).args(line).output();
            }
        }
    }

    fn image(home: &Home, name: &str) -> String {
        let path = format!("{}/{name}", home.path);
        File::create(&path).unwrap().set_len(512 << 20).unwrap();
        path
    }

    fn list(home: &Home) -> serde_json::Value {
        let output = home.command(&["--json", "snapshots"]).output().unwrap();
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn ids(list: &serde_json::Value, start: &str) -> Vec<String> {
        let ids = list["snapshots"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap());
        ids.filter(|id| id.starts_with(start)).map(str::to_owned).collect()
    }

    #[test]
    #[ignore = "changes the computer: see above"]
    fn _real_snapper_on_btrfs() {
        let home = Home::new();
        let image = image(&home, "btrfs.img");
        run("mkfs.btrfs", &["-q", &image]);
        let folder = format!("{}/disk", home.path);
        std::fs::create_dir(&folder).unwrap();
        let mut undo = Undo(Vec::new());
        run("mount", &["-o", "loop", &image, &folder]);
        undo.0.push(("umount", vec![folder.clone()]));
        // A rescue system, or this container, has no message bus.
        let bus: &[&str] = if Path::new("/run/dbus/system_bus_socket").exists() { &[] } else { &["--no-dbus"] };
        let snapper = |line: &[&str]| run("snapper", &[bus, &["-c", "ballast-test"], line].concat()).trim().to_owned();
        snapper(&["create-config", &folder]);
        let forget = [bus, &["-c", "ballast-test", "delete-config"]].concat();
        undo.0.push(("snapper", forget.into_iter().map(str::to_owned).collect()));
        // Its own disk, so its own quota groups.
        run("btrfs", &["quota", "enable", &folder]);
        let change = || home.write("disk/file", &vec![7; 8 << 20]);
        change();
        snapper(&["create", "-d", "one"]);
        change();
        let pre = snapper(&["create", "-t", "pre", "-p"]);
        change();
        snapper(&["create", "-t", "post", "--pre-number", &pre]);
        snapper(&["create", "-d", "marked", "-u", "important=yes"]);
        snapper(&["create", "-d", "two"]);
        snapper(&["create", "-d", "last"]);
        run("btrfs", &["subvolume", "snapshot", "-r", &folder, &format!("{folder}/own")]);
        run("btrfs", &["quota", "rescan", "-w", &folder]);

        let before = list(&home);
        let start = "snapper:ballast-test:";
        assert_eq!(ids(&before, start).len(), 6, "{before}");
        assert_eq!(ids(&before, &format!("btrfs:{folder}:")).len(), 1, "{before}");
        let first = before["snapshots"].as_array().unwrap().iter().find(|s| s["id"] == format!("{start}1")).unwrap();
        assert!(first["bytes"].as_i64().unwrap() > 7 << 20, "{first}");

        let chosen = ["1", "2", "5"].map(|n| format!("{start}{n}"));
        let line = [&["snapshots", "remove"][..], &chosen.each_ref().map(String::as_str)].concat();
        for wrong in ["y", "remove 3", "snapshots"] {
            assert!(home.answer(&line, wrong).contains("Nothing was changed."));
        }
        assert_eq!(ids(&list(&home), start).len(), 6);
        let shown = home.answer(&line, "remove 4");
        assert!(shown.contains("3 of 3") && shown.contains("Removed 4 snapshots."), "{shown}");
        assert_eq!(ids(&list(&home), start), ["4", "6"].map(|n| format!("{start}{n}")));
        let shown = home.answer(&["snapshots", "remove", &format!("{start}6")], "y");
        assert!(shown.contains("newest"), "{shown}");
        println!("{shown}");
    }

    #[test]
    #[ignore = "changes the computer: see above"]
    fn _real_zfs() {
        if !std::fs::read_to_string("/proc/filesystems").unwrap().contains("zfs") {
            println!("The kernel here has no ZFS: nothing was tried.");
            return;
        }
        let home = Home::new();
        let image = image(&home, "zfs.img");
        let mut undo = Undo(Vec::new());
        run("zpool", &["create", "-m", &format!("{}/pool", home.path), "ballasttest", &image]);
        undo.0.push(("zpool", vec!["destroy".into(), "ballasttest".into()]));
        for name in ["daily-2026-12-01-0525", "daily-2026-12-02-0525", "daily-2026-12-03-0525"] {
            home.write("pool/file", name.repeat(1 << 16).as_bytes());
            run("zfs", &["snapshot", &format!("ballasttest@zfs-auto-snap_{name}")]);
        }
        run("zfs", &["hold", "backup", "ballasttest@zfs-auto-snap_daily-2026-12-02-0525"]);
        undo.0.push((
            "zfs",
            ["release", "backup", "ballasttest@zfs-auto-snap_daily-2026-12-02-0525"].map(str::to_owned).into(),
        ));
        // By the real one, and so the newest.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        run("zfs-auto-snapshot", &["--label=hourly", "--keep=9", "ballasttest"]);
        run("zfs", &["snapshot", "ballasttest@own"]);
        let before = list(&home);
        assert_eq!(ids(&before, "zfs:ballasttest@").len(), 5, "{before}");
        let one = "zfs:ballasttest@zfs-auto-snap_daily-2026-12-01-0525";
        let shown = home.answer(&["snapshots", "remove", one], one);
        assert!(shown.contains("Removed 1 snapshot."), "{shown}");
        for stays in ["daily-2026-12-02-0525", "own"] {
            let id = ids(&before, "zfs:ballasttest@").into_iter().find(|id| id.ends_with(stays)).unwrap();
            assert!(home.answer(&["snapshots", "remove", &id], &id).contains("stays."), "{stays}");
        }
        assert_eq!(ids(&list(&home), "zfs:ballasttest@").len(), 4);
        println!("{shown}");
    }
}

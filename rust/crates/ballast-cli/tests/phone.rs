//! `phone` with no phone connected, which is all a test machine has, and on
//! Linux with a program standing in for GVfs's.

#[cfg(target_os = "linux")]
#[path = "common/phone.rs"]
mod a_phone;

use std::process::Command;

fn answer(command: &mut Command, line: &[&str]) -> (serde_json::Value, bool) {
    let output = command.arg("--json").args(line).output().unwrap();
    let answer = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("{line:?}: {}", String::from_utf8_lossy(&output.stderr)));
    (answer, output.status.success())
}

#[test]
fn says_plainly_what_it_can_and_cannot_do() {
    let run = |line: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ballast"));
        answer(command.env("BALLAST_USB_DEVICES", "/no/such/folder"), line)
    };
    let (phones, succeeded) = run(&["phone"]);
    assert_eq!((&phones, succeeded), (&serde_json::json!({"phones": []}), true));
    for line in [&["phone", "delete", "--group", "all"][..], &["phone", "copy", ".", "--group", "all", "--then-delete"]]
    {
        let (refused, succeeded) = run(line);
        assert!(!succeeded && refused["error"].as_str().unwrap().contains("a person's decision"), "{refused}");
    }
}

#[cfg(target_os = "linux")]
mod with_a_phone {
    use super::*;
    use crate::a_phone::Phone;

    fn command(phone: &Phone) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ballast"));
        command.envs(phone.environment()).env("HOME", phone.dir.path());
        command
    }

    #[test]
    fn a_phone_is_read_once_and_let_go() {
        let phone = Phone::new();
        let (answer, succeeded) = answer(&mut command(&phone), &["phone"]);
        assert!(succeeded, "{answer}");
        let found = &answer["phones"][0];
        assert_eq!((&found["name"], &found["can_delete"]), (&"Pixel 9".into(), &true.into()));
        assert_eq!((&found["others"]["items"], &found["others"]["bytes"]), (&2.into(), &8000.into()));
        // One question for each folder, none for what isn't photos.
        let asked = phone.asked();
        assert_eq!(asked.len(), 7, "{asked:#?}");
        assert!(asked.iter().all(|a| !a.contains("Android") && !a.starts_with("copy")), "{asked:#?}");
        assert!(asked.last().unwrap().starts_with("mount -u") && !phone.has("mounted"));
    }

    #[test]
    fn copies_beside_what_is_there() {
        let phone = Phone::new();
        // Mounted by a file manager, so it stays.
        std::fs::write(phone.dir.path().join("mounted"), "").unwrap();
        let out = phone.dir.path().join("out");
        let (answer, _) = answer(&mut command(&phone), &["phone", "copy", out.to_str().unwrap(), "--group", "all"]);
        assert_eq!((&answer["copied"], &answer["kept"], &answer["deleted"]), (&2.into(), &0.into(), &0.into()));
        assert_eq!(std::fs::read(out.join("PXL_1.jpg")).unwrap(), b"mine");
        assert_eq!(std::fs::read(out.join("PXL_1 (2).jpg")).unwrap(), [1; 3000]);
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 3, "nothing half-done is left");
        assert!(phone.has("mounted") && phone.has("phone/Internal/DCIM/Camera/PXL_1.jpg"));
    }

    /// A script that goes on to wipe the phone has to hear of it.
    #[test]
    fn a_copy_that_is_not_whole_fails_with_one_answer() {
        let phone = Phone::new();
        std::fs::write(phone.dir.path().join("cuts"), "").unwrap();
        let out = phone.dir.path().join("out");
        let (answer, succeeded) =
            answer(&mut command(&phone), &["phone", "copy", out.to_str().unwrap(), "--group", "all"]);
        assert_eq!((&answer["copied"], &answer["kept"], succeeded), (&0.into(), &2.into(), false));
        assert!(answer["problem"].as_str().unwrap().contains("isn't complete"), "{answer}");
    }

    #[test]
    fn a_phone_that_does_not_open_says_what_to_tap() {
        let phone = Phone::new();
        std::fs::write(phone.dir.path().join("refuses"), "").unwrap();
        let (answer, succeeded) = answer(&mut command(&phone), &["phone"]);
        let error = answer["error"].as_str().unwrap();
        assert!(!succeeded && error.contains("File transfer") && error.contains("Unable to open"), "{error}");
        std::fs::remove_file(phone.dir.path().join("bin/gio")).unwrap();
        // The computer's own may be there, and knows no such phone.
        let (answer, succeeded) = super::answer(command(&phone).env("PATH", phone.dir.path()), &["phone"]);
        assert!(!succeeded, "{answer}");
    }
}

//! `phone` with no phone connected, which is all a test machine has. On
//! macOS it goes through the real framework.

use std::process::Command;

#[test]
fn says_plainly_what_it_can_and_cannot_do() {
    let run = |line: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_ballast")).arg("--json").args(line).output().unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        (answer, output.status.success())
    };
    let (answer, succeeded) = run(&["phone"]);
    if cfg!(target_os = "macos") {
        assert_eq!((answer, succeeded), (serde_json::json!({"phones": []}), true));
        let (refused, succeeded) = run(&["phone", "delete", "--group", "all"]);
        assert!(!succeeded && refused["error"].as_str().unwrap().contains("a person's decision"), "{refused}");
    } else {
        assert!(!succeeded && answer["error"].as_str().unwrap().contains("can't read phones"), "{answer}");
    }
}

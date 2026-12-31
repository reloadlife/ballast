//! Against the real Homebrew, where there is one (GitHub's machines have it).
//! Only what reads: nothing is installed, upgraded or removed.
#![cfg(unix)]

use std::process::Command;

use serde_json::Value;

#[test]
fn reads_the_real_homebrew() {
    let data = tempfile::tempdir().unwrap();
    let run = |line: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ballast"));
        let output = command.args(["--json", "brew"]).args(line).env("BALLAST_DATA_DIR", data.path()).output().unwrap();
        let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
        (answer, output.status.success())
    };
    let (list, succeeded) = run(&[]);
    if !succeeded {
        assert!(list["error"].as_str().unwrap().contains("Homebrew wasn't found"), "{list}");
        return;
    }
    let packages = list["packages"].as_array().unwrap();
    assert_eq!(list["installed"], packages.len());
    assert!(packages.iter().all(|p| p["installed"].is_string()));
    for line in [&["uninstall", "x"][..], &["cleanup"], &["autoremove"], &["upgrade", "x"]] {
        let (refused, succeeded) = run(line);
        assert!(!succeeded && refused["error"].as_str().unwrap().contains("a person's decision"), "{refused}");
    }
    let (checked, succeeded) = run(&["--check"]);
    assert!(succeeded, "{checked}");
    let (extras, succeeded) = run(&["extras"]);
    assert!(succeeded && extras["old_versions"]["bytes"].is_i64(), "{extras}");
    let (services, succeeded) = run(&["services"]);
    assert!(succeeded && services.is_array(), "{services}");
}

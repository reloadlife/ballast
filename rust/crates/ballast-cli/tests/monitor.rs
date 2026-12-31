//! The real binary measuring the computer it runs on.

use std::process::{Command, Output};

use serde_json::Value;

fn ballast(data: &tempfile::TempDir, line: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ballast")).args(line).env("BALLAST_DATA_DIR", data.path()).output().unwrap()
}

fn json(output: &Output) -> Vec<Value> {
    let text = String::from_utf8(output.stdout.clone()).unwrap();
    text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {text}"))).collect()
}

#[test]
fn watching_prints_a_line_each_time_and_keeps_a_history() {
    let data = tempfile::tempdir().unwrap();
    let output = ballast(&data, &["monitor", "--watch", "1", "--count", "2", "--json"]);
    assert!(output.status.success(), "{output:?}");
    let samples = json(&output);
    assert_eq!(samples.len(), 2);
    assert!(samples.iter().all(|s| s["memory"]["total_bytes"].as_u64() > Some(1 << 28)));

    let past = ballast(&data, &["monitor", "--history", "15m", "--json"]);
    let past: Value = serde_json::from_slice(&past.stdout).unwrap();
    assert_eq!(past["points"].as_array().unwrap().len(), 1, "one is due every 15 seconds");
}

#[test]
fn looking_once_writes_nothing() {
    let data = tempfile::tempdir().unwrap();
    for line in
        [["monitor", "--json"], ["top", "--json"], ["alerts", "--json"], ["sensors", "--json"], ["fans", "--json"]]
    {
        let output = ballast(&data, &line);
        assert!(output.status.success(), "{line:?} {output:?}");
        let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(answer.is_object() && answer.get("error").is_none());
    }
    assert_eq!(std::fs::read_dir(data.path()).unwrap().count(), 0);
}

#[test]
fn quitting_and_fans_are_for_a_person() {
    let data = tempfile::tempdir().unwrap();
    let pid = std::process::id().to_string();
    for line in [
        vec!["top", "--quit", &pid],
        vec!["top", "--quit", &pid, "--force"],
        vec!["top", "--pause", &pid],
        vec!["fans", "--hold", "quiet"],
    ] {
        let output = ballast(&data, &line);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("a person's decision"), "{output:?}");
    }
}

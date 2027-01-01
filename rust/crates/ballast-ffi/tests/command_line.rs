//! The whole command inside another program, as in the Mac app. Linux only,
//! where a scan needs no permission and Trash follows `$HOME`.
#![cfg(target_os = "linux")]

// One test: the command takes the process over, and the app's rules can only
// be set once in it.
#[path = "../../ballast-cli/tests/common/mod.rs"]
mod common;

use std::ffi::{CStr, c_char};
use std::path::Path;

use ballast_ffi::*;

/// Refuses folders called "refused", and every tool's own command.
unsafe extern "C" fn opinion(
    path: *const c_char,
    _: bool,
    _: bool,
    action: *const c_char,
    verdict: *mut BallastVerdict,
) {
    // SAFETY: the texts and the verdict are the library's.
    unsafe {
        let path = CStr::from_ptr(path).to_str().unwrap();
        let action = (!action.is_null()).then(|| CStr::from_ptr(action).to_str().unwrap());
        if path.contains("/refused/") || action.is_some_and(|a| a.contains(r#""type":"command""#)) {
            ballast_verdict_set(verdict, 3, c"The app says no.".as_ptr());
        } else if !path.contains("/silent/") {
            ballast_verdict_set(verdict, 0, c"Fine.".as_ptr());
        }
    }
}

#[test]
fn the_apps_rules_can_refuse_what_the_command_would_clean() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    common::scan_only(&root);
    // SAFETY: the only test in this process, before anything reads them.
    unsafe {
        std::env::set_var("HOME", &root);
        std::env::set_var("BALLAST_DATA_DIR", root.join("data"));
        std::env::remove_var("XDG_DATA_HOME");
    }
    let folder = |name: &str| {
        let modules = root.join(name).join("node_modules");
        std::fs::create_dir_all(&modules).unwrap();
        std::fs::write(root.join(name).join("package.json"), "{}").unwrap();
        std::fs::write(modules.join("a"), vec![7; 2_000_000]).unwrap();
        modules
    };
    let (fine, refused, silent) = (folder("fine"), folder("refused"), folder("silent"));
    let run = |line: &[&str]| {
        let line = ["ballast"].iter().chain(line).map(Into::into).collect();
        command_line(line, opinion)
    };
    assert_eq!(run(&["scan"]), 0);
    let paths: Vec<&str> = [&fine, &refused, &silent].map(|p| p.to_str().unwrap()).into();
    run(&[&["clean", "--yes"], paths.as_slice()].concat());
    assert!(!fine.exists());
    assert!(refused.join("a").exists(), "the app said no");
    assert!(silent.join("a").exists(), "no answer is a no");
    assert_eq!(run(&["undo"]), 0);
    assert!(Path::new(&fine).join("a").exists());
    // SAFETY: no opinion at all.
    assert_ne!(unsafe { ballast_command_line(None) }, 0);
}

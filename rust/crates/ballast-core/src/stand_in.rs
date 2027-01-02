//! Programs that tests make up. The tests in `ballast-cli` use this file too.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Writes an executable script, from another process. Tests run at the same
/// time, and one that starts a program passes on every file that's open then,
/// for a moment. Linux won't run a file somebody can still write to ("Text
/// file busy"), so this process never has the script open.
pub fn script(path: impl AsRef<Path>, text: &str) {
    let path = path.as_ref();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", r#"cat >"$0" && chmod 755 "$0""#]).arg(path).stdin(Stdio::piped());
    let mut shell = shell.spawn().unwrap();
    shell.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    assert!(shell.wait().unwrap().success(), "{} couldn't be written", path.display());
}

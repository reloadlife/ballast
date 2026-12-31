//! Tools' own cleanup commands.

use std::time::Duration;

use crate::command::{CommandError, Run, environment};
use crate::sync::CancelFlag;

/// A cleanup command gets this long before it's stopped.
const TIMEOUT: Duration = Duration::from_secs(600);

/// Programs in /usr/bin that put up an "install developer tools" dialog
/// instead of running when Apple's tools aren't installed.
const DEVELOPER_SHIMS: [&str; 7] = ["xcrun", "pip3", "python3", "git", "swift", "clang", "make"];
const BUILTINS: [&str; 7] = ["true", "false", ":", "echo", "printf", "test", "["];

pub(super) fn run(command: &str, cancel: &CancelFlag) -> Result<(), String> {
    if let Some(problem) = missing_tool(command, environment::path()) {
        return Err(problem);
    }
    match Run::shell(command).timeout(TIMEOUT).cancel(cancel).background().output() {
        Ok(output) if output.succeeded() => Ok(()),
        Ok(output) => Err(failure(command, output.status, &format!("{}\n{}", output.text(), output.errors()))),
        Err(CommandError::TimedOut { .. }) => {
            Err(format!("`{command}` didn't finish within 10 minutes and was stopped."))
        }
        Err(CommandError::Cancelled { .. }) => Err(format!("Stopped before `{command}` finished.")),
        Err(CommandError::Launch { detail, .. }) => Err(format!("`{command}` couldn't start: {detail}")),
    }
}

/// The program a command line starts, with its quotes taken off.
pub fn first_token(command: &str) -> Option<String> {
    let command = command.trim();
    let quote = command.chars().next().filter(|c| matches!(c, '\'' | '"'));
    let Some(quote) = quote else { return command.split_whitespace().next().map(str::to_owned) };
    let mut token = String::new();
    let mut rest = &command[1..];
    loop {
        let end = rest.find(quote)?;
        token.push_str(&rest[..end]);
        rest = &rest[end + 1..];
        // '\'' inside single quotes is one quote.
        match rest.strip_prefix("\\''").filter(|_| quote == '\'') {
            Some(after) => {
                token.push('\'');
                rest = after;
            }
            None => return Some(token).filter(|t| !t.is_empty()),
        }
    }
}

/// Why `command` can't run here, checked before starting it.
pub fn missing_tool(command: &str, path: &str) -> Option<String> {
    let tool = first_token(command).filter(|t| !BUILTINS.contains(&t.as_str()))?;
    let Some(located) = environment::locate(&tool, path) else { return Some(failure(command, 127, "")) };
    let is_shim =
        cfg!(target_os = "macos") && located.starts_with("/usr/bin/") && DEVELOPER_SHIMS.contains(&tool.as_str());
    (is_shim && !has_developer_tools()).then(|| {
        format!("`{tool}` needs Xcode or the Command Line Tools, which aren't installed, so `{command}` couldn't run.")
    })
}

pub(crate) fn has_developer_tools() -> bool {
    let run = Run::new("/usr/bin/xcode-select", ["-p"])
        .timeout(Duration::from_secs(5))
        .environment(environment::diagnostics());
    run.output().is_ok_and(|o| o.succeeded() && !o.text().trim().is_empty() && crate::paths::exists(o.text().trim()))
}

/// Plain words for a failed cleanup command.
pub(super) fn failure(command: &str, status: i32, output: &str) -> String {
    let tool = first_token(command).unwrap_or_else(|| command.to_owned());
    // The shell's "command not found".
    if status == 127 {
        return format!("`{tool}` isn't installed, or isn't on your PATH, so `{command}` couldn't run.");
    }
    if tool == "docker" {
        let output = output.to_lowercase();
        let stopped =
            ["cannot connect to the docker daemon", "docker daemon running", "failed to connect to the docker api"];
        if stopped.iter().any(|s| output.contains(s)) {
            return "Docker isn't running, so nothing was cleaned. Open Docker Desktop or OrbStack, then try again."
                .into();
        }
    }
    // Shells and tools print escape sequences and plugin chatter.
    let plain = |l: &&str| !l.is_empty() && !l.contains(['\u{1b}', '\u{7}']) && !l.contains("zoxide");
    let last = output.lines().map(str::trim).rfind(plain).map(str::to_owned);
    format!("`{command}` failed: {}", last.unwrap_or_else(|| format!("exit status {status}")))
}

/// Without Full Disk Access, asks Finder to empty the Trash, the way its own
/// menu command does.
pub(super) fn empty_trash_in_finder(cancel: &CancelFlag) -> Result<(), String> {
    let script =
        ["-e", "with timeout of 600 seconds", "-e", "tell application \"Finder\" to empty trash", "-e", "end timeout"];
    let run = Run::new("/usr/bin/osascript", script)
        .timeout(Duration::from_secs(660))
        .environment(environment::diagnostics())
        .cancel(cancel);
    let output = run.output().map_err(|e| format!("Finder didn't empty the Trash: {e}"))?;
    if output.succeeded() {
        return Ok(());
    }
    let detail = output.tail();
    if ["-1743", "-10004"].iter().any(|c| detail.contains(c)) || detail.to_lowercase().contains("not authorized") {
        return Err("macOS didn't let Ballast empty the Trash. Give Ballast Full Disk Access in System Settings › Privacy & Security, or allow it to control Finder under Automation, or empty the Trash from Finder.".into());
    }
    Err(format!(
        "Finder couldn't empty the Trash{}",
        if detail.is_empty() { ".".into() } else { format!(": {detail}") }
    ))
}

//! Decisions only a person can make: what needs a look first, and what can't
//! be undone. They're asked for at a terminal, one by one, and there is no
//! option that answers for them: a program or an agent gets a refusal that
//! says so.

use std::io::{IsTerminal, Write};

use ballast_core::{Error, Result};

/// What AI agents set for the commands they run. Some give them a terminal,
/// which would otherwise pass for a person at one.
const AGENTS: [&str; 7] =
    ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CODEX_SANDBOX", "CODEX_CI", "CURSOR_AGENT", "GEMINI_CLI", "AI_AGENT"];

/// Why the programs that called this one don't pass for a person.
#[derive(Debug, PartialEq)]
enum Caller {
    Agent,
    /// run0 starts programs from the system's own service, without a word
    /// about who asked for it.
    Hidden,
}

/// Fails unless someone is at a terminal.
pub fn required() -> Result<()> {
    let is_marked = AGENTS.iter().any(|a| std::env::var_os(a).is_some());
    match if is_marked { Some(Caller::Agent) } else { behind_sudo() } {
        Some(Caller::Agent) => {
            return Err(Error::other(
                "This needs a person's decision, and an AI agent is running this command. Run it in your own terminal.",
            ));
        }
        Some(Caller::Hidden) => {
            return Err(Error::other(
                "This needs a person's decision, and run0 hides who started it. Run it with sudo in your own terminal.",
            ));
        }
        None => {}
    }
    if std::io::stdin().is_terminal() && std::io::stderr().is_terminal() {
        return Ok(());
    }
    Err(Error::other(
        "This needs a person's decision, so it only works typed into a terminal by someone who can answer.",
    ))
}

/// sudo starts programs with a clean environment, so an agent's mark is gone
/// by the time it gets here. The programs that called it still have theirs,
/// which an administrator may read. Only on Linux: macOS keeps the environment
/// of its own programs, such as sudo and the shell, to itself.
fn behind_sudo() -> Option<Caller> {
    let raised = ["SUDO_COMMAND", "SUDO_UID", "DOAS_USER", "PKEXEC_UID"];
    if !cfg!(target_os = "linux") || !raised.iter().any(|name| std::env::var_os(name).is_some()) {
        return None;
    }
    let mut id = std::process::id();
    while id > 1 {
        let environment = std::fs::read(format!("/proc/{id}/environ")).unwrap_or_default();
        if let Some(caller) = caller(&environment) {
            return Some(caller);
        }
        // "12 (a name) S 11 …": the name can hold anything, spaces too.
        let status = std::fs::read(format!("/proc/{id}/stat")).unwrap_or_default();
        let status = String::from_utf8_lossy(&status).into_owned();
        let parent = status.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(1)?.parse().ok());
        id = parent.unwrap_or(0);
    }
    None
}

/// What an environment, as "NAME=value" ending in zeros, says about who it
/// belongs to. Of all of these, only run0 sets SUDO_UID without SUDO_COMMAND.
fn caller(environment: &[u8]) -> Option<Caller> {
    let has =
        |name: &str| environment.split(|b| *b == 0).any(|e| e.split(|b| *b == b'=').next() == Some(name.as_bytes()));
    match () {
        () if AGENTS.iter().any(|a| has(a)) => Some(Caller::Agent),
        () if has("SUDO_UID") && !has("SUDO_COMMAND") => Some(Caller::Hidden),
        () => None,
    }
}

/// Asks, and takes only a clear yes. Enter alone is no.
pub fn agrees(question: &str) -> Result<bool> {
    Ok(is_yes(&ask(&format!("{question} [y/N] "))?))
}

/// For what can't be undone: the name, typed out.
pub fn types(name: &str) -> Result<bool> {
    let answer = ask(&format!("This can't be undone. Type {name} to do it: "))?;
    Ok(!name.is_empty() && answer.trim() == name)
}

fn ask(question: &str) -> Result<String> {
    required()?;
    eprint!("{question}");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(answer)
}

/// Asks for one of the numbers from 1 to `most`; None for Enter alone.
pub fn number(question: &str, most: usize) -> Result<Option<usize>> {
    required()?;
    loop {
        eprint!("{question} [1-{most}, Enter for none] ");
        std::io::stderr().flush()?;
        let mut answer = String::new();
        if std::io::stdin().read_line(&mut answer)? == 0 || answer.trim().is_empty() {
            return Ok(None);
        }
        if let Some(number) = answer.trim().parse().ok().filter(|n| (1..=most).contains(n)) {
            return Ok(Some(number));
        }
    }
}

fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_are_known_by_their_environment() {
        for agent in [&b"HOME=/root\0CLAUDECODE=1\0"[..], b"AI_AGENT=\0", b"SUDO_UID=1\0AI_AGENT=1\0"] {
            assert_eq!(caller(agent), Some(Caller::Agent));
        }
        assert_eq!((caller(b""), caller(b"NOTE=AI_AGENT=1\0MY_AI_AGENT=1\0")), (None, None));
    }

    #[test]
    fn run0_hides_who_called_and_sudo_does_not() {
        assert_eq!(caller(b"SUDO_USER=me\0SUDO_UID=1000\0SUDO_GID=1000\0"), Some(Caller::Hidden));
        assert_eq!(caller(b"SUDO_COMMAND=/bin/sh\0SUDO_USER=me\0SUDO_UID=1000\0"), None);
    }

    #[test]
    fn only_a_clear_yes_counts() {
        assert!(is_yes("y\n") && is_yes(" Yes \r\n"));
        assert!(!is_yes("\n") && !is_yes("yeah no") && !is_yes("n"));
    }
}

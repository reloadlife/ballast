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

/// Fails unless someone is at a terminal.
pub fn required() -> Result<()> {
    if AGENTS.iter().any(|a| std::env::var_os(a).is_some()) || is_agent_behind_sudo() {
        return Err(Error::other(
            "This needs a person's decision, and an AI agent is running this command. Run it in your own terminal.",
        ));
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
/// which an administrator may read.
#[cfg(target_os = "linux")]
fn is_agent_behind_sudo() -> bool {
    let raised = ["SUDO_COMMAND", "DOAS_USER", "PKEXEC_UID"];
    if !raised.iter().any(|name| std::env::var_os(name).is_some()) {
        return false;
    }
    let mut id = std::os::unix::process::parent_id();
    while id > 1 {
        let environment = std::fs::read(format!("/proc/{id}/environ")).unwrap_or_default();
        if is_agent(&environment) {
            return true;
        }
        // "12 (a name) S 11 …": the name can hold anything, spaces too.
        let status = std::fs::read(format!("/proc/{id}/stat")).unwrap_or_default();
        let status = String::from_utf8_lossy(&status).into_owned();
        let parent = status.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(1)?.parse().ok());
        id = parent.unwrap_or(0);
    }
    false
}

#[cfg(not(target_os = "linux"))]
fn is_agent_behind_sudo() -> bool {
    false
}

/// Whether an environment, as "NAME=value" ending in zeros, is an agent's.
#[cfg(any(target_os = "linux", test))]
fn is_agent(environment: &[u8]) -> bool {
    let name = |entry: &[u8]| entry.split(|b| *b == b'=').next().map(<[u8]>::to_vec);
    environment.split(|b| *b == 0).filter_map(name).any(|name| AGENTS.iter().any(|a| a.as_bytes() == name))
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
        assert!(is_agent(b"HOME=/root\0CLAUDECODE=1\0") && is_agent(b"AI_AGENT=\0"));
        assert!(!is_agent(b"") && !is_agent(b"NOTE=AI_AGENT=1\0MY_AI_AGENT=1\0"));
    }

    #[test]
    fn only_a_clear_yes_counts() {
        assert!(is_yes("y\n") && is_yes(" Yes \r\n"));
        assert!(!is_yes("\n") && !is_yes("yeah no") && !is_yes("n"));
    }
}

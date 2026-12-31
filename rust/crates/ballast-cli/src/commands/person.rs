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
    if AGENTS.iter().any(|a| std::env::var_os(a).is_some()) {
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
    fn only_a_clear_yes_counts() {
        assert!(is_yes("y\n") && is_yes(" Yes \r\n"));
        assert!(!is_yes("\n") && !is_yes("yeah no") && !is_yes("n"));
    }
}

//! `ballast`: the engine on the command line, for people and agents.
//!
//! What it may clean is narrower than what an app may: only what Ballast
//! lists itself and calls safe, only to the Trash, and only once told to
//! (`--yes`). Everything else is listed with the reason and left to a person.

mod commands;
mod interrupt;
mod output;

use std::process::ExitCode;

use clap::Parser;

use commands::Command;
use output::Output;

#[derive(Parser)]
#[command(
    name = "ballast",
    version,
    about = "See what fills your disk, and clean what is safe to remove.",
    max_term_width = 100
)]
struct Arguments {
    /// Print JSON a program can read
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

fn main() -> ExitCode {
    #[cfg(unix)]
    // SAFETY: before any other thread. `ballast list | head` should end
    // quietly, not with an error about a closed pipe.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let arguments = Arguments::parse();
    let output = Output { json: arguments.json };
    match commands::run(arguments.command, &output) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            output.fail(&error.to_string());
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    #[test]
    fn the_command_line_is_consistent() {
        super::Arguments::command().debug_assert();
    }
}

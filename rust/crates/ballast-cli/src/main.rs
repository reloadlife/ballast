use std::process::ExitCode;

fn main() -> ExitCode {
    ExitCode::from(ballast_cli::run(std::env::args_os().collect()))
}

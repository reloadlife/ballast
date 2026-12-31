use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("ballast {} (engine {})", env!("CARGO_PKG_VERSION"), ballast_core::index::SCHEMA_VERSION);
    ExitCode::SUCCESS
}

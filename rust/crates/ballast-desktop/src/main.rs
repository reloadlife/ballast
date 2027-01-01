//! Ballast's app for Linux and Windows. The Mac has the SwiftUI app: there
//! this is an empty program, so the workspace still builds as one.

// No console window behind the app.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(target_os = "macos"))]
mod app;
#[cfg(not(target_os = "macos"))]
mod background;
#[cfg(not(target_os = "macos"))]
mod pages;
#[cfg(not(target_os = "macos"))]
mod start;
#[cfg(not(target_os = "macos"))]
mod state;
#[cfg(not(target_os = "macos"))]
mod ui;

#[cfg(not(target_os = "macos"))]
use ballast_app as logic;

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    if let Some(code) = background::run() {
        return code.into();
    }
    start::run();
    std::process::ExitCode::SUCCESS
}

#[cfg(target_os = "macos")]
fn main() {
    eprintln!("On a Mac, use Ballast.app.");
}

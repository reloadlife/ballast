//! Ballast's next app for Linux and Windows, drawn with Libbhoo. It gets the
//! pages of `ballast-desktop` one at a time, and takes over once it has them
//! all. What the pages decide and say is in `ballast-app`, for both.

// No console window behind the app.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod apps;
mod assets;
mod chart;
mod cleanup;
mod drives;
mod duplicates;
mod explorer;
mod files;
mod growth;
mod health;
mod history;
mod home;
mod media;
mod performance;
mod phone;
mod projects;
mod snapshots;
mod state;
mod system_data;
mod ui;

use std::cell::Cell;
use std::rc::Rc;

use ballast_app::palette::Palette;
use ballast_app::saved::{Appearance, Saved};
use bhoo::window::{self, FrameAction, WindowOptions};
use bhoo::{ColorScheme, Rect};

use app::App;
use ui::{Look, color, theme};

const ID: &str = "dev.mamad.ballast";

fn main() -> std::process::ExitCode {
    // For a check that the program can draw at all: one frame, and out.
    let is_check = std::env::args_os().skip(1).any(|argument| argument == "--check");
    let mut saved = Saved::load();
    let (width, height) = saved.window.unwrap_or((1080., 760.));
    let options = WindowOptions {
        title: "Ballast".into(),
        app_id: Some(ID.into()),
        size: [width.clamp(480., 4000.) as u32, height.clamp(420., 4000.) as u32],
        min_size: Some([480, 420]),
        close_on_escape: false,
        app_fonts: assets::fonts(),
        display_font: Some(assets::DISPLAY),
        ..WindowOptions::default()
    };
    let choice = match saved.appearance {
        Appearance::System => None,
        Appearance::Light => Some(ColorScheme::Light),
        Appearance::Dark => Some(ColorScheme::Dark),
    };
    let (light, dark) = (Palette::new(false, color), Palette::new(true, color));
    let size = Rc::new(Cell::new((width, height)));
    let (drawn, mut app) = (size.clone(), None);
    let result = window::run(options, move |frame| {
        let scheme = frame.use_color_scheme(choice, theme(&light), theme(&dark));
        let look = Look { palette: if scheme == ColorScheme::Dark { dark } else { light } };
        // Libbhoo leaves a margin around what it lays out.
        let inner = frame.available();
        let window = Rect { x: 0., y: 0., width: inner.width + inner.x * 2., height: inner.height + inner.y * 2. };
        drawn.set((window.width, window.height));
        let app = app.get_or_insert_with(|| App::new(frame.waker()));
        let action = app.show(frame, &look, window);
        if is_check { FrameAction::Exit } else { action }
    });
    if let Err(error) = result {
        eprintln!("ballast: the window couldn't be opened: {error}");
        return std::process::ExitCode::FAILURE;
    }
    if !is_check && saved.window != Some(size.get()) {
        saved.window = Some(size.get());
        let _ = saved.save();
    }
    std::process::ExitCode::SUCCESS
}

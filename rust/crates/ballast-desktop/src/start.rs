use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};

use crate::app::{self, Root};
use crate::state::Ballast;
use crate::ui::{Theme, assets};

const ID: &str = "dev.mamad.ballast";

#[cfg(not(windows))]
fn application() -> gpui::Result<gpui::Application> {
    Ok(gpui_platform::application())
}

#[cfg(windows)]
fn application() -> gpui::Result<gpui::Application> {
    let platform = gpui_platform_windows::WindowsPlatform::new(false)?;
    Ok(gpui::Application::with_platform(std::rc::Rc::new(platform)))
}

pub fn run() {
    let application = match application() {
        Ok(application) => application,
        Err(error) => return eprintln!("ballast: the window system couldn't be reached: {error:#}"),
    };
    application.with_assets(assets::Assets).run(|cx: &mut App| {
        if let Err(error) = assets::add_fonts(cx) {
            eprintln!("ballast: {error}");
        }
        app::bind_keys(cx);
        cx.set_app_identity(ID, "Ballast");
        let model = cx.new(Ballast::new);
        let saved = model.read(cx).saved.clone();
        Theme::apply(saved.appearance, cx.window_appearance(), cx);
        let (width, height) = saved.window.unwrap_or((1080., 760.));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(width.clamp(480., 4000.)), px(height.clamp(420., 4000.))),
                cx,
            ))),
            window_min_size: Some(size(px(480.), px(420.))),
            titlebar: Some(TitlebarOptions { title: Some("Ballast".into()), ..Default::default() }),
            app_id: Some(ID.into()),
            // Where the app draws its own frame, its corners are round.
            #[cfg(target_os = "linux")]
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let opening = cx.open_window(options, move |window, cx| {
            Theme::apply(saved.appearance, window.appearance(), cx);
            let root = cx.new(|cx| Root::new(model.clone(), window, cx));
            app::relay_questions(&root, &model, window, cx);
            root
        });
        cx.spawn(async move |cx| {
            if let Err(error) = opening.await {
                eprintln!("ballast: the window couldn't be opened: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}

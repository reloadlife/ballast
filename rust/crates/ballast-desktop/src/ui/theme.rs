//! Ballast's colours, as GPUI takes them.

use std::ops::Deref;

use gpui::{App, Global, Hsla, WindowAppearance, rgb};

use crate::logic::palette::Palette;
use crate::logic::saved::Appearance;

#[derive(Clone, Copy)]
pub struct Theme(Palette<Hsla>);

impl Global for Theme {}

impl Deref for Theme {
    type Target = Palette<Hsla>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Theme {
    pub fn new(is_dark: bool) -> Self {
        Self(Palette::new(is_dark, |hex, opacity| Hsla::from(rgb(hex)).opacity(opacity)))
    }

    /// Follows the system unless Settings says otherwise.
    pub fn apply(choice: Appearance, system: WindowAppearance, cx: &mut App) {
        let is_dark = match choice {
            Appearance::System => matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark),
            Appearance::Light => false,
            Appearance::Dark => true,
        };
        if cx.try_global::<Self>().is_none_or(|t| t.is_dark != is_dark) {
            cx.set_global(Self::new(is_dark));
            cx.refresh_windows();
        }
    }
}

pub fn theme(cx: &App) -> Theme {
    *cx.global::<Theme>()
}

/// Figures that line up in a column.
pub const TEXT: &str = if cfg!(windows) { "Segoe UI" } else { "Inter" };
/// The one figure that owns a page.
pub const HERO: &str = "Barlow Condensed";

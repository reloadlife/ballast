//! Ballast's colours, the same as the Mac app's `ChartPalette`: ink and
//! concrete greys carry everything, and orange means one thing only: what
//! can be cleaned, and the button that does it.

use ballast_core::safety::Level;
use ballast_core::status::Kind;
use gpui::{App, Global, Hsla, WindowAppearance, rgb};

use crate::logic::block::Part;
use crate::logic::saved::Appearance;

#[derive(Clone, Copy)]
pub struct Theme {
    pub is_dark: bool,
    /// The page.
    pub water: Hsla,
    /// Groups of rows on it.
    pub shoal: Hsla,
    pub sidebar: Hsla,
    /// Hairlines, and what's under the pointer.
    pub contour: Hsla,
    pub text: Hsla,
    pub quiet: Hsla,
    /// Data, light to heavy.
    pub depth: [Hsla; 5],
    /// Text on each of those.
    pub on_depth: [Hsla; 5],
    pub land: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub on_accent: Hsla,
    pub on_ink: Hsla,
    pub hazard: Hsla,
    /// Deletes for good. White on it reads at 5.7:1.
    pub destructive: Hsla,
    pub safe: Hsla,
    pub caution: Hsla,
    pub blocked: Hsla,
}

impl Global for Theme {}

fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Theme {
    pub fn new(is_dark: bool) -> Self {
        let pick = |light: u32, dark: u32| color(if is_dark { dark } else { light });
        let light_label = pick(0xFFFFFF, 0xF4F7F6);
        let dark_label = pick(0x0B1719, 0x0A1112);
        Self {
            is_dark,
            water: pick(0xE9ECEA, 0x0E1517),
            shoal: pick(0xF8F9F8, 0x182123),
            sidebar: pick(0xDCE1DE, 0x090F10),
            contour: if is_dark { color(0xC4D6D3).opacity(0.15) } else { color(0x21383A).opacity(0.16) },
            text: pick(0x16201F, 0xE6EBEA),
            quiet: pick(0x4F5F5E, 0xB0BDBB),
            depth: [
                pick(0xD2D9D6, 0x263437),
                pick(0xAAB7B4, 0x3B4E51),
                pick(0x80928F, 0x7D9696),
                pick(0x415A5B, 0xA6BBB8),
                pick(0x182B2D, 0xDFE8E5),
            ],
            on_depth: if is_dark {
                [light_label, light_label, dark_label, dark_label, dark_label]
            } else {
                [dark_label, dark_label, dark_label, light_label, light_label]
            },
            land: pick(0xBFC4C0, 0x474C4A),
            accent: pick(0xF4602A, 0xFF6B2C),
            accent_soft: pick(0xF9A886, 0xB94F22),
            on_accent: color(0x150A04),
            on_ink: pick(0xFFFFFF, 0x0A1112),
            hazard: pick(0xB0162F, 0xFF7088),
            destructive: color(0xC4271B),
            safe: pick(0x176D50, 0x64CDA4),
            caution: pick(0x8B5200, 0xF4B967),
            blocked: pick(0x556463, 0xA9B8B6),
        }
    }

    pub fn ink(&self) -> Hsla {
        self.depth[4]
    }

    pub fn part(&self, part: Part) -> Hsla {
        match part {
            Part::Kind(Kind::Applications) => self.depth[4],
            Part::Kind(Kind::YourFiles) => self.depth[3],
            Part::Kind(Kind::Caches) => self.accent,
            Part::Kind(Kind::BuildFiles) => self.accent_soft,
            Part::Kind(Kind::System) => self.land,
            Part::Trash => self.depth[1],
            Part::Free => self.shoal,
        }
    }

    pub fn level(&self, level: Level) -> Hsla {
        match level {
            Level::Safe => self.safe,
            Level::Caution => self.caution,
            Level::QuitFirst | Level::Blocked => self.blocked,
        }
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

//! Ballast's colours, the same as the Mac app's `ChartPalette`: ink and
//! concrete greys carry everything, and orange means one thing only: what
//! can be cleaned, and the button that does it.

use ballast_core::safety::Level;
use ballast_core::status::Kind;

use super::block::Part;

/// `C` is the colour type of whatever draws the app.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette<C> {
    pub is_dark: bool,
    /// The page.
    pub water: C,
    /// Groups of rows on it.
    pub shoal: C,
    pub sidebar: C,
    /// Hairlines, and what's under the pointer.
    pub contour: C,
    pub text: C,
    pub quiet: C,
    /// Data, light to heavy.
    pub depth: [C; 5],
    /// Text on each of those.
    pub on_depth: [C; 5],
    pub land: C,
    pub accent: C,
    pub accent_soft: C,
    pub on_accent: C,
    pub on_ink: C,
    pub hazard: C,
    /// Deletes for good. White on it reads at 5.7:1.
    pub destructive: C,
    pub safe: C,
    pub caution: C,
    pub blocked: C,
}

impl<C: Copy> Palette<C> {
    /// `color` turns 0xRRGGBB and an opacity into one.
    pub fn new(is_dark: bool, color: impl Fn(u32, f32) -> C) -> Self {
        let pick = |light: u32, dark: u32| color(if is_dark { dark } else { light }, 1.0);
        let light_label = pick(0xFFFFFF, 0xF4F7F6);
        let dark_label = pick(0x0B1719, 0x0A1112);
        Self {
            is_dark,
            water: pick(0xE9ECEA, 0x0E1517),
            shoal: pick(0xF8F9F8, 0x182123),
            sidebar: pick(0xDCE1DE, 0x090F10),
            contour: if is_dark { color(0xC4D6D3, 0.15) } else { color(0x21383A, 0.16) },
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
            on_accent: color(0x150A04, 1.0),
            on_ink: pick(0xFFFFFF, 0x0A1112),
            hazard: pick(0xB0162F, 0xFF7088),
            destructive: color(0xC4271B, 1.0),
            safe: pick(0x176D50, 0x64CDA4),
            caution: pick(0x8B5200, 0xF4B967),
            blocked: pick(0x556463, 0xA9B8B6),
        }
    }

    pub fn ink(&self) -> C {
        self.depth[4]
    }

    pub fn part(&self, part: Part) -> C {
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

    pub fn level(&self, level: Level) -> C {
        match level {
            Level::Safe => self.safe,
            Level::Caution => self.caution,
            Level::QuitFirst | Level::Blocked => self.blocked,
        }
    }
}

/// The verdict's shape says it; colour is the second cue, and never red.
pub fn verdict_icon(level: Level) -> &'static str {
    match level {
        Level::Safe => "circle-check",
        Level::QuitFirst => "circle-pause",
        Level::Caution => "triangle-alert",
        Level::Blocked => "lock",
    }
}

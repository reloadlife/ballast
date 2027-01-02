//! Icons and fonts, inside the program: there's nothing to install or to
//! look for at run time.

use std::cell::RefCell;
use std::collections::HashMap;

use bhoo::{AppFonts, Image};

macro_rules! icons {
    ($($name:literal)*) => {
        const ICONS: &[(&str, &str)] =
            &[$(($name, include_str!(concat!("../../ballast-desktop/assets/icons/", $name, ".svg")))),*];
    };
}

icons! {
    "activity" "arrow-up" "check" "chevron-down" "chevron-right" "circle" "circle-alert" "circle-check" "app-window" "camera" "circle-pause" "copy" "copy-check"
    "download" "external-link" "fan" "file" "flame" "folder" "folder-open" "folder-tree" "git-branch" "hard-drive" "heart-pulse" "history" "house" "info" "layers" "layout-grid" "lock" "minus" "music"
    "plus" "refresh-cw" "search" "shield" "smartphone" "sparkles" "terminal" "thermometer" "trash-2" "trending-up" "triangle-alert" "undo-2" "usb" "x"
}

thread_local! {
    /// Made when they are first drawn, and then kept: 9 KB each.
    static MADE: RefCell<HashMap<&'static str, Image>> = RefCell::default();
}

/// None for a name that isn't in the program.
pub fn icon(name: &str) -> Option<Image> {
    let (name, svg) = ICONS.iter().find(|(known, _)| *known == name)?;
    MADE.with_borrow_mut(|made| {
        if let Some(image) = made.get(name) {
            return Some(image.clone());
        }
        let image = Image::line_icon(svg)?;
        made.insert(name, image.clone());
        Some(image)
    })
}

/// Windows has a good text face of its own; what a Linux desktop has can't
/// be known.
pub fn fonts() -> Option<AppFonts> {
    #[cfg(windows)]
    return None;
    #[cfg(not(windows))]
    Some(AppFonts {
        regular: include_bytes!("../../ballast-desktop/assets/fonts/Inter-Regular.otf"),
        medium: Some(include_bytes!("../../ballast-desktop/assets/fonts/Inter-Medium.otf")),
        bold: Some(include_bytes!("../../ballast-desktop/assets/fonts/Inter-SemiBold.otf")),
    })
}

/// For large figures, on both.
pub const DISPLAY: &[u8] = include_bytes!("../../ballast-desktop/assets/fonts/BarlowCondensed-Bold.ttf");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_can_be_drawn_and_an_unknown_one_is_none() {
        for (name, _) in ICONS {
            assert!(icon(name).is_some(), "{name}");
        }
        assert!(icon("nope").is_none());
    }
}

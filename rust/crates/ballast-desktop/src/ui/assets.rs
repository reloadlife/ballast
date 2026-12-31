//! Icons and fonts, inside the program: there's nothing to install or to
//! look for at run time.

use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

macro_rules! icons {
    ($($name:literal)*) => {
        const ICONS: &[(&str, &[u8])] = &[$(($name, include_bytes!(concat!("../../assets/icons/", $name, ".svg")))),*];
    };
}

icons! {
    "activity" "app-window" "arrow-up" "camera" "check" "chevron-down" "chevron-right" "circle" "circle-alert" "circle-check" "circle-pause"
    "copy" "copy-check" "download" "external-link" "eye" "fan" "file" "flame" "folder" "folder-open" "folder-tree" "git-branch"
    "hard-drive" "heart-pulse" "history" "house" "info" "layers" "layout-grid" "lock" "minus" "music" "package" "plus" "refresh-cw"
    "search" "settings" "shield" "smartphone" "sparkles" "square" "terminal" "thermometer" "trash-2" "trending-up" "triangle-alert" "undo-2" "usb"
    "x"
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS.iter().find(|(name, _)| *name == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS.iter().map(|(name, _)| SharedString::from(*name)).collect())
    }
}

/// Windows has a good text face of its own; what a Linux desktop has can't
/// be known.
const FONTS: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/BarlowCondensed-Bold.ttf"),
    #[cfg(not(windows))]
    include_bytes!("../../assets/fonts/Inter-Regular.otf"),
    #[cfg(not(windows))]
    include_bytes!("../../assets/fonts/Inter-Medium.otf"),
    #[cfg(not(windows))]
    include_bytes!("../../assets/fonts/Inter-SemiBold.otf"),
];

pub fn add_fonts(cx: &App) -> Result<()> {
    cx.text_system().add_fonts(FONTS.iter().map(|font| Cow::Borrowed(*font)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_an_svg_and_an_unknown_one_is_none() {
        for name in Assets.list("").unwrap() {
            let bytes = Assets.load(&name).unwrap().unwrap();
            assert!(std::str::from_utf8(&bytes).unwrap().contains("<svg"), "{name}");
        }
        assert!(Assets.load("nope").unwrap().is_none());
    }
}

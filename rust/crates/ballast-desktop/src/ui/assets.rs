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
    "arrow-up" "check" "chevron-down" "chevron-right" "circle" "circle-alert" "circle-check" "circle-pause" "copy"
    "external-link" "eye" "file" "flame" "folder" "folder-open" "folder-tree" "hard-drive" "history" "house" "info"
    "layout-grid" "lock" "minus" "plus" "refresh-cw" "search" "settings" "sparkles" "square" "terminal" "trash-2"
    "triangle-alert" "undo-2" "usb" "x"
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
pub fn add_fonts(cx: &App) -> Result<()> {
    let mut fonts: Vec<&'static [u8]> = vec![include_bytes!("../../assets/fonts/BarlowCondensed-Bold.ttf")];
    #[cfg(not(windows))]
    fonts.extend([
        include_bytes!("../../assets/fonts/Inter-Regular.otf").as_slice(),
        include_bytes!("../../assets/fonts/Inter-Medium.otf"),
        include_bytes!("../../assets/fonts/Inter-SemiBold.otf"),
    ]);
    cx.text_system().add_fonts(fonts.into_iter().map(Cow::Borrowed).collect())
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

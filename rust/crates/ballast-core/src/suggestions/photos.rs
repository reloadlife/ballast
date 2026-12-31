//! Caches inside Photos libraries that Photos makes again. The originals and
//! the library's database are never offered.

use super::Context;
use crate::catalog::Category::{AppData, Caches};
use crate::catalog::CleanAction::Contents;
use crate::catalog::Found;
use crate::paths::{self, join};
use crate::system::System;

const FLOOR: i64 = 20 << 20;

const CACHES: [(&str, &str); 6] = [
    ("database/search/Spotlight", "Photos search index cache"),
    ("resources/derivatives", "Photos thumbnails & preview cache"),
    ("resources/caches", "Photos compute cache"),
    ("private/com.apple.mediaanalysisd/caches", "Photos media analysis cache"),
    ("private/com.apple.photoanalysisd/caches", "Photos analysis cache"),
    ("scopes/cloudsharing/caches", "Photos shared albums cache"),
];

pub(super) fn source(context: &Context) -> Vec<Found> {
    find(context, FLOOR)
}

pub(super) fn find(context: &Context, floor: i64) -> Vec<Found> {
    if context.system != System::Mac {
        return Vec::new();
    }
    let pictures = context.at("Pictures");
    let mut libraries = context.reader.subfolders(&pictures);
    libraries.retain(|r| paths::extension(&r.name) == "photoslibrary");
    let several = libraries.len() > 1;
    let mut all = Vec::new();
    for library in &libraries {
        let name = library.name.rsplit_once('.').map_or("", |(name, _)| name);
        let suffix = if several { format!(" ({name})") } else { String::new() };
        for (sub, label) in CACHES {
            let path = join(&join(&pictures, &library.name), sub);
            all.extend(context.folder(format!("{label}{suffix}"), path, AppData, Contents, floor));
        }
    }
    let container = context.at("Library/Containers/com.apple.Photos/Data/Library/Caches");
    all.extend(context.folder("Photos container cache", container, Caches, Contents, floor));
    all
}

//! Caches and indexes of JetBrains IDEs and Android Studio, for each
//! version. The folder around them also holds Local History, which nothing
//! makes again, so it's never offered as a whole.

use super::Context;
use crate::catalog::{Category, CleanAction, Found};
use crate::paths::join;
use crate::system::System;

const FLOOR: i64 = 10 << 20;

pub(super) fn source(context: &Context) -> Vec<Found> {
    find(context, FLOOR)
}

pub(super) fn find(context: &Context, floor: i64) -> Vec<Found> {
    let caches = context.at(match context.system {
        System::Mac => "Library/Caches",
        System::Linux => ".cache",
        System::Windows => "AppData/Local",
    });
    let mut all = Vec::new();
    for (vendor, prefix) in [("JetBrains", ""), ("Google", "AndroidStudio")] {
        let root = join(&caches, vendor);
        for version in context.reader.subfolders(&root).iter().filter(|v| v.name.starts_with(prefix)) {
            for (folder, what) in [("caches", "caches"), ("index", "indexes")] {
                let path = join(&join(&root, &version.name), folder);
                let name = format!("{} {what}", version.name);
                all.extend(context.folder(name, path, Category::Caches, CleanAction::Remove, floor));
            }
        }
    }
    all
}

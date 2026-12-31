//! Telegram's temporary files, caches, downloaded media and local databases,
//! for each account.

use super::Context;
use crate::catalog::Category::{AppData, Caches};
use crate::catalog::CleanAction::{Contents, Remove};
use crate::catalog::Found;
use crate::paths::join;
use crate::system::System;

const FLOOR: i64 = 10 << 20;
/// Group container of the App Store, direct and beta versions alike.
pub(super) const GROUP: &str = "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram";
pub(super) const TEMPORARY: &str = "Library/Containers/ru.keepcoder.Telegram/Data/tmp";

pub(super) fn source(context: &Context) -> Vec<Found> {
    find(context, FLOOR)
}

pub(super) fn find(context: &Context, floor: i64) -> Vec<Found> {
    match context.system {
        System::Mac => mac(context, floor),
        System::Linux => desktop(context, ".local/share/TelegramDesktop", floor),
        System::Windows => desktop(context, "AppData/Roaming/Telegram Desktop", floor),
    }
}

/// Telegram Desktop keeps nothing but media outside its sign-in data.
fn desktop(context: &Context, root: &str, floor: i64) -> Vec<Found> {
    let folder = join(&context.at(root), "tdata/user_data");
    let parts = [("cache", "Telegram downloaded media"), ("media_cache", "Telegram downloaded videos")];
    parts.iter().filter_map(|(f, name)| context.folder(*name, join(&folder, f), AppData, Remove, floor)).collect()
}

fn mac(context: &Context, floor: i64) -> Vec<Found> {
    let mut all: Vec<Found> = Vec::new();
    all.extend(context.folder("Telegram temporary files", context.at(TEMPORARY), Caches, Contents, floor));
    let group = context.at(GROUP);
    // One for each version of the app: appstore, beta, stable…
    let mut variants = Vec::new();
    for variant in context.reader.subfolders(&group).into_iter().filter(|v| !v.name.starts_with('.')) {
        let mut accounts = context.reader.subfolders(&join(&group, &variant.name));
        accounts.retain(|a| a.name.starts_with("account-"));
        variants.push((variant.name, accounts));
    }
    let several = variants.iter().filter(|(_, accounts)| !accounts.is_empty()).count() > 1;
    for (variant, accounts) in &variants {
        let folder = join(&group, variant);
        let suffix = if several { format!(" ({variant})") } else { String::new() };
        for (sub, name, action) in [
            ("lottie-animations", "Telegram sticker animation cache", Remove),
            ("logs", "Telegram logs", Remove),
            ("temp", "Telegram shared temp files", Contents),
            ("Wallpapers", "Telegram cached wallpapers", Remove),
        ] {
            all.extend(context.folder(format!("{name}{suffix}"), join(&folder, sub), Caches, action, floor));
        }
        for (number, account) in accounts.iter().enumerate() {
            let tag = match (several, accounts.len() > 1) {
                (true, true) => format!(" ({variant} · account {})", number + 1),
                (true, false) => format!(" ({variant})"),
                (false, true) => format!(" (account {})", number + 1),
                (false, false) => String::new(),
            };
            let folder = join(&folder, &account.name);
            for (sub, name, category, action) in [
                ("cached", "Telegram account cache", Caches, Remove),
                ("loom-plugins/sound-cache", "Telegram sound cache", Caches, Remove),
                // Both come back from Telegram's servers.
                ("postbox/media", "Telegram downloaded media", AppData, Contents),
                ("postbox/db", "Telegram chat database", AppData, Remove),
            ] {
                all.extend(context.folder(format!("{name}{tag}"), join(&folder, sub), category, action, floor));
            }
        }
    }
    all
}

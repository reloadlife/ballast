//! Big screen recordings where each system saves them. Personal files: only
//! ever offered to look at. They come from the index's list of big files.

use super::Context;
use crate::apps::plist;
use crate::catalog::{Category, CleanAction, Found, Target};
use crate::paths::{self, join};
use crate::system::System;

const FLOOR: i64 = 50 << 20;

pub(super) fn source(context: &Context) -> Vec<Found> {
    find(context, &folders(context), FLOOR)
}

pub(super) fn find(context: &Context, folders: &[String], floor: i64) -> Vec<Found> {
    let mut all: Vec<Found> = Vec::new();
    for folder in folders {
        for file in context.reader.large_files_in(folder).into_iter().map(|r| r.file) {
            let path = join(folder, &file.name);
            if file.bytes < floor || !is_recording(&file.name) || !paths::exists(&path) {
                continue;
            }
            let name = format!("Screen recording: {}", file.name);
            let target = Target::new(name, path, Category::Personal, Some(CleanAction::Remove)).file();
            all.push(Found::new(target, file.bytes).newest(file.modified));
        }
    }
    all.sort_by_key(|f| std::cmp::Reverse(f.bytes));
    all
}

fn folders(context: &Context) -> Vec<String> {
    let mut folders = match context.system {
        System::Mac => vec![context.at("Pictures/Screenshots"), context.at("Desktop")],
        System::Linux => {
            let videos = linux_videos(context).unwrap_or_else(|| context.at("Videos"));
            vec![join(&videos, "Screencasts"), videos]
        }
        System::Windows => vec![context.at("Videos/Screen Recordings"), context.at("Videos/Captures")],
    };
    if context.system == System::Mac {
        // Where Screenshot was told to save instead.
        let settings = plist(&context.at("Library/Preferences/com.apple.screencapture.plist"));
        let chosen = settings.as_ref().and_then(|s| s.get("location")?.as_string()).filter(|l| !l.is_empty());
        let chosen = chosen.map(|l| l.strip_prefix('~').map_or(l.to_owned(), |rest| format!("{}{rest}", context.home)));
        folders.extend(chosen.map(|l| l.trim_end_matches('/').to_owned()));
    }
    folders.sort();
    folders.dedup();
    folders
}

/// The folder has a name in the person's language.
fn linux_videos(context: &Context) -> Option<String> {
    let text = std::fs::read_to_string(context.at(".config/user-dirs.dirs")).ok()?;
    let folder = text.lines().find_map(|l| l.trim().strip_prefix("XDG_VIDEOS_DIR="))?.trim_matches('"');
    let folder = folder.strip_prefix("$HOME").map_or(folder.to_owned(), |rest| format!("{}{rest}", context.home));
    Some(folder.trim_end_matches('/').to_owned()).filter(|f| f.starts_with('/') && f != context.home)
}

pub(super) fn is_recording(name: &str) -> bool {
    let name = name.to_lowercase();
    matches!(paths::extension(&name).as_str(), "mov" | "mp4" | "m4v" | "webm" | "mkv")
        && ["screen recording", "screen_recording", "screen-recording", "screencast"]
            .iter()
            .any(|s| name.starts_with(s))
}

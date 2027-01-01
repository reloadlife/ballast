//! What a computer that was never scanned sees.

use super::text::TRASH;

pub const TITLE: &str = "See what's taking up space";
pub const SCANNING: &str = "Measuring your disk…";
pub const NOTE: &str = "Ballast measures every folder once, which takes a minute or two on most disks. After that it opens \
                        at once, and scans again only when you ask.";

/// An icon, and what it stands for.
pub fn facts() -> [(&'static str, &'static str, String); 3] {
    [
        (
            "folder-tree",
            "It only reads",
            "A scan looks at names and sizes, never inside your files, and changes nothing on the disk but Ballast's \
             own index."
                .into(),
        ),
        (
            "circle-check",
            "Everything gets a verdict",
            "Each item says whether it's safe to clean and why. Your documents, keys and app data are protected."
                .into(),
        ),
        (
            "undo-2",
            "You can change your mind",
            format!("Cleaning moves things to the {TRASH} unless you say otherwise, and Put Back returns them."),
        ),
    ]
}

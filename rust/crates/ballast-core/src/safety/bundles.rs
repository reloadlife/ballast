//! Packages apps keep a whole library in.

use crate::paths;

/// By extension, the app to manage each one with.
const APPS: [(&str, &str); 11] = [
    ("photoslibrary", "Photos"),
    ("photolibrary", "iPhoto"),
    ("aplibrary", "Aperture"),
    ("musiclibrary", "Music"),
    ("tvlibrary", "TV"),
    ("fcpbundle", "Final Cut Pro"),
    ("imovielibrary", "iMovie"),
    ("logicx", "Logic Pro"),
    ("band", "GarageBand"),
    ("lrcat", "Lightroom Classic"),
    ("photoboothlibrary", "Photo Booth"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryBundle {
    /// The bundle itself.
    pub path: String,
    /// The app that manages it.
    pub app: &'static str,
    /// The path is inside the bundle rather than the bundle.
    pub is_inside: bool,
}

impl LibraryBundle {
    fn name(&self) -> &str {
        paths::name(&self.path)
    }
    pub fn reason(&self) -> String {
        let (name, app) = (self.name(), self.app);
        format!(
            "{name} is a whole {app} library. Removing it deletes everything in it; manage it in {app} instead if you can."
        )
    }
    pub fn inside_reason(&self) -> String {
        let (name, app) = (self.name(), self.app);
        format!(
            "Part of {name}, a {app} library. Removing pieces of it can damage the whole library; manage it in {app}."
        )
    }
    pub fn holder_reason(&self) -> String {
        format!("Holds {}, a {} library. Removing this folder deletes the library with it.", self.name(), self.app)
    }
}

fn app(name: &str) -> Option<&'static str> {
    let extension = paths::extension(name);
    APPS.iter().find(|(e, _)| *e == extension).map(|(_, app)| *app)
}

/// The outermost library bundle `path` is or is inside.
pub fn library_bundle(path: &str) -> Option<LibraryBundle> {
    let mut end = 0;
    for part in path.split('/') {
        end += part.len();
        if let Some(app) = app(part) {
            return Some(LibraryBundle {
                path: path[..end].to_owned(),
                app,
                is_inside: end < path.trim_end_matches('/').len(),
            });
        }
        end += 1;
    }
    None
}

/// A library bundle directly inside the folder at `path`.
pub fn held_library_bundle(path: &str) -> Option<LibraryBundle> {
    paths::names_in(path)
        .into_iter()
        .find_map(|name| Some(LibraryBundle { app: app(&name)?, path: paths::join(path, &name), is_inside: false }))
}

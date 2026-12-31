//! desktop.json: what only this app remembers. Settings that matter to the
//! engine are in settings.json, which the command line reads too.

use ballast_core::{Error, Result, paths, storage};
use serde::{Deserialize, Serialize};

use super::findings::Dismissals;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn title(self) -> &'static str {
        match self {
            Self::System => "Same as system",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub appearance: Appearance,
    pub dismissed: Dismissals,
    /// Width and height of the window, in logical pixels.
    pub window: Option<(f32, f32)>,
}

impl Saved {
    fn path() -> String {
        paths::join(paths::support_dir(), "desktop.json")
    }

    /// Nothing here is worth an error: what can't be read starts over.
    pub fn load() -> Self {
        std::fs::read(paths::native(&Self::path()))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let text = serde_json::to_vec_pretty(self).map_err(|e| Error::other(e.to_string()))?;
        storage::write_if_changed(&Self::path(), &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_unknown_keys_are_fine() {
        let saved: Saved = serde_json::from_str(r#"{"appearance": "dark", "later": 1}"#).unwrap();
        assert_eq!((saved.appearance, saved.window), (Appearance::Dark, None));
        let again: Saved = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(again, saved);
    }
}

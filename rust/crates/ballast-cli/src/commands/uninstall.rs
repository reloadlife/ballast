use ballast_core::apps::unused::App;
use ballast_core::cleaner::PlanItem;
use ballast_core::reader::Reader;
use ballast_core::{Error, Result};

use super::{Session, absolute, apps, clean, person};

#[derive(clap::Args)]
pub struct Options {
    /// Names, identifiers or paths of apps
    #[arg(required = true)]
    apps: Vec<String>,
}

/// Only for someone at a terminal: an app's data is theirs to give up.
pub fn run(options: &Options) -> Result<()> {
    let installed = apps::installed()?;
    person::required()?;
    let session = Session::new()?;
    let reader = Reader::startup().ok();
    let mut items: Vec<PlanItem> = Vec::new();
    for asked in &options.apps {
        let found = find(asked, &installed)?;
        let mut app = match found.as_slice() {
            [app] => (*app).clone(),
            [] => {
                return Err(Error::other(format!(
                    "No app that can be removed is called {asked}. See `ballast apps --all`."
                )));
            }
            several => {
                let paths: Vec<&str> = several.iter().map(|a| a.bundle.path.as_str()).collect();
                return Err(Error::other(format!("Which one? Give its path: {}", paths.join(", "))));
            }
        };
        app.measure(reader.as_ref());
        items.push(app.item(&session.rules));
    }
    clean::decide(items, false, &session, None)
}

fn find<'a>(asked: &str, installed: &'a [App]) -> Result<Vec<&'a App>> {
    let path = absolute(asked)?;
    let name = asked.trim_end_matches(".app").to_lowercase();
    let exact: Vec<&App> = installed.iter().filter(|a| a.bundle.path == path || a.bundle.id == asked).collect();
    Ok(if exact.is_empty() {
        installed.iter().filter(|a| a.bundle.name.to_lowercase() == name).collect()
    } else {
        exact
    })
}

#[cfg(test)]
mod tests {
    use ballast_core::apps::AppBundle;

    use super::*;

    #[test]
    fn an_app_is_found_by_exactly_what_was_typed() {
        let app = |path: &str, name: &str, id: &str| App {
            bundle: AppBundle { path: path.into(), name: name.into(), id: id.into(), groups: Vec::new() },
            last_used: None,
            data: Vec::new(),
            bytes: 0,
            data_bytes: 0,
        };
        let root = if cfg!(windows) { "C:" } else { "" };
        let path = |name: &str| format!("{root}/Applications/{name}.app");
        let installed = [
            app(&path("Slack"), "Slack", "com.tinyspeck.slackmacgap"),
            app(&path("Python 3.12/IDLE"), "IDLE", "org.python.IDLE"),
            app(&path("Python 3.13/IDLE"), "IDLE", "org.python.IDLE"),
        ];
        let count = |asked: &str| find(asked, &installed).unwrap().len();
        assert_eq!((count("slack"), count("Slack.app"), count("com.tinyspeck.slackmacgap")), (1, 1, 1));
        assert_eq!((count("Sla"), count("com.tinyspeck"), count("")), (0, 0, 0));
        assert_eq!((count("IDLE"), count(&path("Python 3.13/IDLE"))), (2, 1));
    }
}

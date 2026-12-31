use ballast_core::apps::unused::App;
use ballast_core::cleaner::PlanItem;
use ballast_core::programs::{Preview, Program, Programs};
use ballast_core::reader::Reader;
use ballast_core::text::plain;
use ballast_core::{Error, Result, format, platform};

use super::{Session, absolute, apps, clean, person};

#[derive(clap::Args)]
pub struct Options {
    /// Names, identifiers or paths of apps
    #[arg(required = true)]
    apps: Vec<String>,
}

/// Only for someone at a terminal: an app's data is theirs to give up.
pub fn run(options: &Options) -> Result<()> {
    person::required()?;
    if !cfg!(target_os = "macos") {
        return programs(&options.apps);
    }
    let installed = apps::installed();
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

/// On Linux and Windows, by what installed them. That can't be undone, so
/// each is typed out.
fn programs(asked: &[String]) -> Result<()> {
    platform::check_account()?;
    let programs = Programs::current();
    let listing = programs.list(None);
    for asked in asked {
        let program: &Program = match listing.find(asked).as_slice() {
            [program] => program,
            [] => {
                listing.problems.iter().for_each(|p| println!("{}", plain(p)));
                return Err(Error::other(format!(
                    "No installed app is called {}. See `ballast apps --all`.",
                    plain(asked)
                )));
            }
            several => {
                let names: Vec<String> =
                    several.iter().map(|p| format!("{} ({} {})", p.id, p.source.word(), p.version)).collect();
                return Err(Error::other(plain(&format!(
                    "Several apps are called that, and Ballast won't pick one: {}",
                    names.join(", ")
                ))));
            }
        };
        // Read once, now that there's something to judge.
        let session = Session::new()?;
        let preview = programs
            .preview(program, &listing, &session.rules)
            .map_err(|e| Error::other(plain(&format!("{} stays: {e}", program.name))))?;
        show(&preview);
        if preview.command.is_none() {
            println!(
                "Nothing here can ask for an administrator's password. Run it yourself: {}",
                plain(&preview.by_hand)
            );
            continue;
        }
        if !person::types(&preview.confirmation)? {
            println!("Nothing was changed.");
            continue;
        }
        println!("Once it has begun, Control-C doesn't stop it.");
        match programs.uninstall(&preview, &listing, &session.rules) {
            Ok(removed) => println!("{}", plain(&removed.message)),
            Err(Error::Cancelled) => {
                println!("Nothing was changed: the administrator's password wasn't given.");
                continue;
            }
            Err(error) => return Err(error),
        }
        // Data is a separate question, and goes to the Trash.
        if let Some(item) = programs.leftovers(program, &session.rules) {
            clean::decide(vec![item], false, &session, None)?;
        }
    }
    Ok(())
}

fn show(preview: &Preview) {
    let program = &preview.program;
    let size = program.bytes.map_or(String::new(), |b| format!(", {}", format::bytes(b)));
    let title = format!("{} {}", program.name, program.version);
    println!("\n{}", plain(&format!("{} ({}{size})", title.trim_end(), program.source.word())));
    if !preview.removes.is_empty() {
        println!("Uninstalls {}", plain(&preview.removes.join(", ")));
    }
    for also in &preview.also {
        let app = also.app.as_ref().map_or(String::new(), |a| format!(" ({a})"));
        println!("  and {}", plain(&format!("{}{app}", also.package)));
    }
    if !program.others.is_empty() {
        println!("Apps in it: {}, {}", plain(&program.name), plain(&program.others.join(", ")));
    }
    preview.notes.iter().for_each(|note| println!("{}", plain(note)));
    if let Some(command) = &preview.command {
        println!("Runs: {}", plain(&command.join(" ")));
    }
    println!("It's removed for good, not to the Trash.");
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

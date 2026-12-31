use ballast_core::homebrew::{self, CleanupPreview, Failure, Homebrew, Kind, Package, Sort};
use ballast_core::reader::Reader;
use ballast_core::text::plain;
use ballast_core::{Error, Result, format, platform};
use serde::Serialize;

use super::person;
use crate::output::{Output, date, size};

#[derive(clap::Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct Options {
    #[command(subcommand)]
    action: Option<Action>,
    #[command(flatten)]
    list: List,
}

#[derive(clap::Args)]
struct List {
    /// Only packages whose name or description contains this
    text: Option<String>,
    /// Only packages with an update
    #[arg(long)]
    outdated: bool,
    #[arg(long, value_enum, default_value = "name")]
    sort: Order,
    /// Ask Homebrew what has an update, from what it knows already
    #[arg(long)]
    check: bool,
    /// Let Homebrew download its list of new versions first
    #[arg(long)]
    update: bool,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Order {
    Name,
    Size,
    OldestUse,
    NewestUse,
}

#[derive(clap::Subcommand)]
enum Action {
    /// What Homebrew can clean up: unneeded dependencies, old versions, downloads
    Extras,
    /// Background services and whether they run
    Services,
    /// Upgrade one package, after you confirm it at a terminal
    Upgrade { package: String },
    /// Uninstall one package, after you confirm it at a terminal
    Uninstall { package: String },
    /// Uninstall dependencies nothing needs, after you confirm it at a terminal
    Autoremove,
    /// Remove old versions of packages, after you confirm it at a terminal
    Cleanup {
        /// Everything Homebrew downloaded too
        #[arg(long)]
        downloads: bool,
    },
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let brew = Homebrew::find().ok_or_else(|| {
        Error::other("Homebrew wasn't found in /opt/homebrew, /usr/local or /home/linuxbrew/.linuxbrew.")
    })?;
    // All but these save something, or change what's installed.
    let only_reads = match &options.action {
        None => !options.list.check && !options.list.update,
        Some(action) => matches!(action, Action::Services),
    };
    if !only_reads {
        platform::check_account()?;
    }
    match &options.action {
        None => list(&options.list, &brew, output),
        Some(Action::Extras) => extras(&brew, output),
        Some(Action::Services) => services(&brew, output),
        Some(Action::Upgrade { package }) => {
            person::required()?;
            let package = find(package, brew.packages(None))?;
            let question =
                format!("Upgrade {} {}? Packages it needs may be upgraded with it.", package.name, package.installed);
            decide(person::agrees(&question)?, || brew.upgrade(&package))
        }
        Some(Action::Uninstall { package }) => {
            person::required()?;
            let package = find(package, brew.packages(None))?;
            println!("This uninstalls {} {}.", package.name, package.installed);
            decide(person::types(package.token())?, || brew.uninstall(&package))
        }
        Some(Action::Autoremove) => {
            person::required()?;
            let orphans = brew.extras()?.orphans.unwrap_or_default();
            if orphans.is_empty() {
                println!("There are no unneeded dependencies to remove.");
                return Ok(());
            }
            orphans.iter().for_each(|o| println!("{}", plain(o)));
            println!("This uninstalls all of these. Nothing installed needs them.");
            decide(person::types("uninstall")?, || brew.remove_orphans())
        }
        Some(Action::Cleanup { downloads }) => {
            person::required()?;
            let extras = brew.extras()?;
            let preview = if *downloads { extras.full_cleanup } else { extras.old_versions }.unwrap_or_default();
            if preview.items.is_empty() {
                println!("There's nothing to clean up.");
                return Ok(());
            }
            for item in &preview.items {
                println!("{}  {}", item.bytes.map_or_else(|| " ".repeat(10), size), plain(&item.path));
            }
            println!("This deletes all of these, {}.", format::bytes(preview.bytes));
            decide(person::types("delete")?, || brew.clean_up(*downloads))
        }
    }
}

fn decide(agreed: bool, change: impl FnOnce() -> std::result::Result<String, Failure>) -> Result<()> {
    if !agreed {
        println!("Nothing was changed.");
        return Ok(());
    }
    let done = change()
        .map_err(|f| Error::other([Some(f.message), f.command].into_iter().flatten().collect::<Vec<_>>().join("\n")))?;
    println!("{done}");
    Ok(())
}

/// By name, short name, or "cask:name" where a formula has the same one.
fn find(asked: &str, packages: Vec<Package>) -> Result<Package> {
    let exact = |p: &Package| p.name == asked || p.id() == asked;
    let is_match: &dyn Fn(&Package) -> bool =
        if packages.iter().any(exact) { &exact } else { &|p: &Package| p.token() == asked };
    let mut found: Vec<Package> = packages.into_iter().filter(|p| is_match(p)).collect();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(Error::other(format!("Homebrew hasn't installed {}.", plain(asked)))),
        _ => {
            let ids: Vec<String> = found.iter().map(Package::id).collect();
            Err(Error::other(format!("Which one: {}?", ids.join(" or "))))
        }
    }
}

#[derive(Serialize)]
struct Row {
    name: String,
    kind: Kind,
    installed: String,
    available: String,
    outdated: bool,
    pinned: bool,
    description: String,
    /// Another installed package needs it.
    needed: bool,
    /// Installed for a package that's gone.
    unneeded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_used: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    old_versions: Vec<String>,
}

#[derive(Serialize)]
struct Answer {
    prefix: String,
    installed: usize,
    outdated: usize,
    packages: Vec<Row>,
}

fn list(options: &List, brew: &Homebrew, output: &Output) -> Result<()> {
    let mut packages = brew.packages(Reader::startup().ok().as_ref());
    if options.check || options.update {
        brew.check(&mut packages, options.update)?;
    }
    let order = match options.sort {
        Order::Name => Sort::Name,
        Order::Size => Sort::Size,
        Order::OldestUse => Sort::OldestUse,
        Order::NewestUse => Sort::NewestUse,
    };
    homebrew::sort(&mut packages, order);
    let leaves = homebrew::leaves(&packages);
    let text = options.text.as_deref().unwrap_or("").to_lowercase();
    let is_shown = |p: &&Package| {
        (!options.outdated || p.outdated) && format!("{} {}", p.name, p.description).to_lowercase().contains(&text)
    };
    let answer = Answer {
        prefix: brew.prefix.clone(),
        installed: packages.len(),
        outdated: packages.iter().filter(|p| p.outdated).count(),
        packages: packages
            .iter()
            .filter(is_shown)
            .map(|p| Row {
                name: p.name.clone(),
                kind: p.kind,
                installed: p.installed.clone(),
                available: p.available.clone(),
                outdated: p.outdated,
                pinned: p.pinned,
                description: p.description.clone(),
                needed: !leaves.contains(&p.id()),
                unneeded: p.orphaned,
                bytes: p.bytes,
                size: p.bytes.map(format::bytes),
                last_used: p.last_used.and_then(date),
                old_versions: p.old_versions.clone(),
            })
            .collect(),
    };
    output.show(&answer, |a| {
        for p in &a.packages {
            let update = if p.outdated { format!(" → {}", p.available) } else { String::new() };
            let notes = [(p.kind == Kind::Cask, "app"), (p.pinned, "pinned"), (p.unneeded, "nothing needs it")];
            let notes: Vec<&str> = notes.into_iter().filter(|(is, _)| *is).map(|(_, note)| note).collect();
            let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(", ")) };
            let line = format!("{} {}{update}{notes}  {}", p.name, p.installed, p.description);
            println!("{}  {}", p.bytes.map_or_else(|| " ".repeat(10), size), plain(line.trim_end()));
        }
        let when = if options.check || options.update { "" } else { " as of the last check (--check asks again)" };
        println!("{} installed, {} with an update{when}.", a.installed, a.outdated);
    })
}

#[derive(Serialize)]
struct Extras {
    unneeded: Vec<String>,
    old_versions: Preview,
    with_downloads: Preview,
}

#[derive(Serialize)]
struct Preview {
    bytes: i64,
    size: String,
    paths: Vec<String>,
}

impl Preview {
    fn new(preview: Option<CleanupPreview>) -> Self {
        let preview = preview.unwrap_or_default();
        Self {
            bytes: preview.bytes,
            size: format::bytes(preview.bytes),
            paths: preview.items.into_iter().map(|i| i.path).collect(),
        }
    }
}

fn extras(brew: &Homebrew, output: &Output) -> Result<()> {
    let extras = brew.extras()?;
    let answer = Extras {
        unneeded: extras.orphans.unwrap_or_default(),
        old_versions: Preview::new(extras.old_versions),
        with_downloads: Preview::new(extras.full_cleanup),
    };
    output.show(&answer, |a| {
        println!("{}  old versions: `ballast brew cleanup`", size(a.old_versions.bytes));
        println!("{}  and every download: `ballast brew cleanup --downloads`", size(a.with_downloads.bytes));
        if a.unneeded.is_empty() {
            println!("No unneeded dependencies.");
        } else {
            println!("Nothing needs these (`ballast brew autoremove`): {}", plain(&a.unneeded.join(", ")));
        }
    })
}

#[derive(Serialize)]
struct ServiceRow {
    name: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<String>,
}

fn services(brew: &Homebrew, output: &Output) -> Result<()> {
    let services = brew.services()?;
    let rows: Vec<ServiceRow> =
        services.into_iter().map(|s| ServiceRow { name: s.name, status: s.status, user: s.user }).collect();
    output.show(&rows, |rows| {
        if rows.is_empty() {
            println!("No installed package has a service.");
        }
        for row in rows {
            println!("{:10}  {}", plain(&row.status), plain(&row.name));
        }
    })
}

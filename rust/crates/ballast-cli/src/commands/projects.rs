use ballast_core::apps::Inventory;
use ballast_core::artifacts::ArtifactKind;
use ballast_core::catalog::Found;
use ballast_core::preferences::Preferences;
use ballast_core::projects::{self, Project, Sort};
use ballast_core::reader::Reader;
use ballast_core::safety::Rules;
use ballast_core::sync::unix_now;
use ballast_core::text::plain;
use ballast_core::{Result, dates, format};
use serde::Serialize;

use crate::output::{Output, scanned, size};

#[derive(clap::Args)]
pub struct Options {
    #[arg(long, value_enum, default_value = "size")]
    sort: Order,
    /// Only projects nothing has changed in for this many days
    #[arg(long, value_name = "DAYS")]
    idle: Option<u32>,
    /// How many to show
    #[arg(long, value_name = "N", default_value_t = 50)]
    limit: usize,
    /// List each project's build folders too
    #[arg(long)]
    folders: bool,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Order {
    /// What cleaning gives back, most first
    Size,
    /// Longest unused first
    Unused,
    Name,
}

#[derive(Serialize)]
struct Row {
    name: String,
    path: String,
    is_repository: bool,
    /// Of its build folders.
    bytes: i64,
    size: String,
    worktrees: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_changed: Option<String>,
    build_folders: Vec<Folder>,
    #[serde(skip)]
    changed: Option<i64>,
}

#[derive(Serialize)]
struct Folder {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<ArtifactKind>,
    bytes: i64,
    size: String,
}

impl From<&Found> for Folder {
    fn from(found: &Found) -> Self {
        Self { path: found.target.path.clone(), kind: found.kind, bytes: found.bytes, size: format::bytes(found.bytes) }
    }
}

impl From<&Project> for Row {
    fn from(project: &Project) -> Self {
        let bytes = project.reclaim().most();
        Self {
            name: project.name().to_owned(),
            path: project.path.clone(),
            is_repository: project.is_repository,
            bytes,
            size: format::bytes(bytes),
            worktrees: project.worktrees,
            last_changed: project.changed.map(dates::to_iso),
            build_folders: project.folders.iter().map(Folder::from).collect(),
            changed: project.changed,
        }
    }
}

#[derive(Serialize)]
struct Answer {
    #[serde(skip_serializing_if = "Option::is_none")]
    scanned_at: Option<String>,
    found: usize,
    projects: Vec<Row>,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let reader = Reader::startup()?;
    let rules = Rules::current(Inventory::default(), &Preferences::load()?);
    let mut list = projects::all(&reader, &rules)?;
    if let Some(days) = options.idle {
        let now = unix_now();
        list.retain(|p| p.is_idle(days.into(), now));
    }
    let order = match options.sort {
        Order::Size => Sort::Reclaim,
        Order::Unused => Sort::Changed,
        Order::Name => Sort::Name,
    };
    projects::sort(&mut list, order);
    let at = reader.scanned_at();
    let answer = Answer {
        scanned_at: at.map(dates::to_iso),
        found: list.len(),
        projects: list.iter().take(options.limit).map(Row::from).collect(),
    };
    output.show(&answer, |a| {
        for project in &a.projects {
            let mut notes =
                vec![project.changed.map_or("last change unknown".into(), |c| format!("changed {}", dates::ago(c)))];
            match project.worktrees {
                0 => {}
                1 => notes.push("1 worktree".into()),
                count => notes.push(format!("{count} worktrees")),
            }
            println!("{}  {} ({})", size(project.bytes), plain(&project.path), notes.join(", "));
            for folder in project.build_folders.iter().filter(|_| options.folders) {
                println!("            {}  {}", size(folder.bytes), plain(&folder.path));
            }
        }
        println!(
            "{} of {} shown, with what their build folders take. `ballast clean <folder>` moves one to the Trash. {}",
            a.projects.len(),
            a.found,
            scanned(at)
        );
    })
}

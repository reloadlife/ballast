use ballast_core::apps::Inventory;
use ballast_core::preferences::Preferences;
use ballast_core::reader::Reader;
use ballast_core::safety::Rules;
use ballast_core::scan::{self, Job};
use ballast_core::sync::few_at_a_time;
use ballast_core::text::plain;
use ballast_core::worktrees::{self, Git, Worktree};
use ballast_core::{Error, Result, format, paths, platform};
use serde::Serialize;

use super::{absolute, person};
use crate::output::{Output, size};

#[derive(clap::Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct Options {
    #[command(subcommand)]
    action: Option<Action>,
    /// A repository; every one in the index with extra worktrees if left out
    repository: Option<String>,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Remove a worktree through Git, after you confirm it at a terminal
    Remove { path: String },
    /// Build folders in a worktree that `clean` could take
    Builds { path: String },
}

#[derive(Serialize)]
struct Answer {
    repositories: Vec<Repository>,
}

#[derive(Serialize)]
struct Repository {
    path: String,
    worktrees: Vec<Row>,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

#[derive(Serialize)]
struct Row {
    path: String,
    branch: String,
    head: String,
    is_main: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size: Option<String>,
    /// Nothing in it would be lost. Removing it still needs a person.
    can_remove: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    /// About commits that are on no remote; the branch keeps them.
    #[serde(skip_serializing_if = "Option::is_none")]
    unpushed: Option<String>,
}

/// What's protected in Settings counts; what's running doesn't, or an open
/// agent would hold up every worktree in its folder.
fn rules(preferences: &Preferences) -> Rules<'static> {
    Rules::current(Inventory::default(), preferences)
}

/// Why it can't be removed, and what whoever decides should know.
fn verdict(git: &Git, tree: &Worktree, rules: &Rules) -> (Option<String>, Option<String>) {
    let reason = git.check(tree, rules).unwrap_or_else(|e| Some(format!("Couldn't verify this worktree: {e}")));
    let unpushed = if tree.is_main || tree.is_prunable { None } else { git.pushed(tree).note() };
    (reason, unpushed)
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    let preferences = Preferences::load()?;
    match &options.action {
        Some(Action::Remove { path }) => return remove(path, &preferences),
        Some(Action::Builds { path }) => return builds(path, output),
        None => {}
    }
    let reader = Reader::startup();
    let repositories = match &options.repository {
        Some(path) => vec![absolute(path)?],
        None => {
            let mut found = worktrees::repositories(reader.as_ref().map_err(|e| Error::other(e.to_string()))?)?;
            found.retain(|r| worktrees::registered(r) > 0);
            found
        }
    };
    let (git, rules) = (Git::default(), rules(&preferences));
    let lists = few_at_a_time(2, &repositories, &git.cancel, |r| git.list(r));
    let trees: Vec<&Worktree> = lists.iter().flatten().flatten().flatten().collect();
    let verdicts = few_at_a_time(2, &trees, &git.cancel, |tree| verdict(&git, tree, &rules));
    let mut rows = trees.into_iter().zip(verdicts).map(|(tree, verdict)| {
        let (reason, unpushed) = verdict.unwrap_or_else(|| (Some("It wasn't checked.".into()), None));
        let bytes = reader.as_ref().ok().and_then(|r| r.size(&tree.path));
        Row {
            path: tree.path.clone(),
            branch: tree.label().to_owned(),
            head: tree.head.clone(),
            is_main: tree.is_main,
            bytes,
            size: bytes.map(format::bytes),
            can_remove: reason.is_none(),
            reason,
            unpushed,
        }
    });
    let repositories = repositories.into_iter().zip(&lists).map(|(path, list)| match list {
        Some(Ok(list)) => Repository { path, worktrees: rows.by_ref().take(list.len()).collect(), problem: None },
        Some(Err(e)) => Repository { path, worktrees: Vec::new(), problem: Some(e.to_string()) },
        None => Repository { path, worktrees: Vec::new(), problem: Some("It wasn't checked.".into()) },
    });
    let answer = Answer { repositories: repositories.collect() };
    output.show(&answer, |a| {
        if a.repositories.is_empty() {
            println!("No repository in the index has extra worktrees.");
        }
        for repository in &a.repositories {
            println!("{}", plain(&repository.path));
            if let Some(problem) = &repository.problem {
                println!("  {}", plain(problem));
            }
            for row in repository.worktrees.iter().filter(|r| !r.is_main) {
                let bytes = row.bytes.map_or_else(|| " ".repeat(10), size);
                println!("{bytes}  {}  {}", plain(&row.branch), plain(&row.path));
                let reason = row.reason.as_deref().unwrap_or("Can go: `ballast worktrees remove`. Its branch stays.");
                for line in [Some(reason), row.unpushed.as_deref()].into_iter().flatten() {
                    println!("            {}", plain(line));
                }
            }
        }
    })
}

/// The worktree at `path`, and the repository it belongs to.
fn find(git: &Git, path: &str) -> Result<(Worktree, String)> {
    let path = absolute(path)?;
    if !worktrees::is_repository(&path) {
        return Err(Error::other(format!("{} isn't the top of a Git worktree.", plain(&path))));
    }
    let list = git.list(&path)?;
    let repository = list.first().map(|w| w.path.clone());
    let real = paths::canonical(&path);
    let tree = list.into_iter().find(|w| paths::canonical(&w.path) == real);
    tree.zip(repository).ok_or_else(|| Error::other(format!("Git doesn't list {} as a worktree.", plain(&path))))
}

fn remove(path: &str, preferences: &Preferences) -> Result<()> {
    person::required()?;
    platform::check_account()?;
    let (git, rules) = (Git::default(), rules(preferences));
    let (tree, repository) = find(&git, path)?;
    let (reason, unpushed) = verdict(&git, &tree, &rules);
    println!("{}  {}", plain(tree.label()), plain(&tree.path));
    if let Some(reason) = reason {
        return Err(Error::other(plain(&reason)));
    }
    println!(
        "No changed, untracked or ignored files besides build output. Its branch and commits stay in {}.",
        plain(&repository)
    );
    if let Some(unpushed) = unpushed {
        println!("{unpushed}");
    }
    println!("This deletes the worktree's folder.");
    // A name that can't be shown as it is can't be typed either.
    let name = paths::name(&tree.path);
    if !person::types(if plain(name) == name { name } else { "remove" })? {
        println!("Nothing was changed.");
        return Ok(());
    }
    git.remove(&tree, &repository, &rules)?;
    println!("Worktree removed. Its branch and commits were kept.");
    // The index catches up later when this fails.
    scan::remeasure(std::slice::from_ref(&tree.path), &[], preferences, &Job::default());
    Ok(())
}

#[derive(Serialize)]
struct Builds {
    path: String,
    build_folders: Vec<Build>,
}

#[derive(Serialize)]
struct Build {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    bytes: Option<i64>,
}

fn builds(path: &str, output: &Output) -> Result<()> {
    let git = Git::default();
    let (tree, _) = find(&git, path)?;
    let reader = Reader::startup().ok();
    let folders = git.build_folders(&tree)?.into_iter();
    let build_folders =
        folders.map(|path| Build { bytes: reader.as_ref().and_then(|r| r.size(&path)), path }).collect();
    output.show(&Builds { path: tree.path, build_folders }, |a| {
        for folder in &a.build_folders {
            println!("{}  {}", folder.bytes.map_or_else(|| " ".repeat(10), size), plain(&folder.path));
        }
        println!("{} build folders. `ballast clean <folder>` moves one to the Trash.", a.build_folders.len());
    })
}

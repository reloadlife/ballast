use std::time::{Duration, Instant};

use ballast_core::monitor::snapshot::{Process, Snapshot};
use ballast_core::monitor::stop::{self, Action};
use ballast_core::monitor::{Details, text};
use ballast_core::{Error, Result};
use clap::ValueEnum;
use serde::Serialize;

use super::monitor::{APP_COLUMNS, App, measured, rounded};
use super::person;
use crate::output::Output;

#[derive(clap::Args)]
pub struct Options {
    /// What to sort by
    #[arg(long, value_enum, default_value_t = By::Cpu)]
    by: By,
    /// How many to show
    #[arg(long, value_name = "N", default_value_t = 15)]
    limit: usize,
    /// Only names with this in them
    #[arg(long, value_name = "TEXT")]
    search: Option<String>,
    /// Single processes instead of apps with their helpers
    #[arg(long)]
    processes: bool,
    /// A closer look at one process
    #[arg(long, value_name = "PID", group = "act")]
    inspect: Option<u32>,
    /// Ask an app to quit, after asking you
    #[arg(long, value_name = "APP|PID", group = "act")]
    quit: Option<String>,
    /// End it without asking the app; unsaved changes are lost
    #[arg(long, requires = "quit")]
    force: bool,
    /// Stop it from running until --resume, after asking you
    #[arg(long, value_name = "APP|PID", group = "act")]
    pause: Option<String>,
    /// Let it run again, after asking you
    #[arg(long, value_name = "APP|PID", group = "act")]
    resume: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum By {
    Cpu,
    Memory,
}

#[derive(Serialize)]
struct Line {
    pid: u32,
    parent: u32,
    name: String,
    cpu_percent: f64,
    memory_bytes: u64,
    memory: String,
    threads: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    rosetta: bool,
    can_quit: bool,
    path: String,
}

impl Line {
    fn new(p: &Process) -> Self {
        Self {
            pid: p.pid,
            parent: p.parent,
            name: p.name().to_owned(),
            cpu_percent: rounded(p.cpu),
            memory_bytes: p.memory,
            memory: text::memory(p.memory),
            threads: p.threads,
            paused: p.paused,
            rosetta: p.program.translated,
            can_quit: p.can_stop(),
            path: p.program.path.clone(),
        }
    }
}

#[derive(Serialize)]
struct Answer {
    #[serde(skip_serializing_if = "Option::is_none")]
    apps: Option<Vec<App>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    processes: Option<Vec<Line>>,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    if let Some(pid) = options.inspect {
        return inspect(pid, output);
    }
    let action = match (&options.quit, &options.pause, &options.resume) {
        (Some(who), _, _) => Some((who, if options.force { Action::Force } else { Action::Quit })),
        (_, Some(who), _) => Some((who, Action::Pause)),
        (_, _, Some(who)) => Some((who, Action::Resume)),
        _ => None,
    };
    if let Some((who, action)) = action {
        return act(who, action);
    }
    // Someone looking for a name wants it even when it's idle.
    let now = measured(options.search.is_some());
    let search = options.search.as_deref().unwrap_or("").to_lowercase();
    let matches = |name: &str| name.to_lowercase().contains(&search);
    let answer = if options.processes {
        let mut found: Vec<&Process> = now.processes.iter().filter(|p| matches(p.name())).collect();
        if options.by == By::Memory {
            found.sort_by_key(|p| std::cmp::Reverse(p.memory));
        }
        Answer { apps: None, processes: Some(found.into_iter().take(options.limit).map(Line::new).collect()) }
    } else {
        // An app is found by its helpers too.
        let any = |g: &&_| {
            let g: &ballast_core::monitor::groups::Group = g;
            matches(&g.name) || g.processes.iter().any(|p| matches(p.name()))
        };
        let mut found: Vec<_> = now.groups.iter().filter(any).collect();
        if options.by == By::Memory {
            found.sort_by_key(|g| std::cmp::Reverse(g.memory));
        }
        Answer { apps: Some(found.into_iter().take(options.limit).map(App::new).collect()), processes: None }
    };
    output.show(&answer, |a| {
        println!("{APP_COLUMNS}");
        for app in a.apps.iter().flatten() {
            println!("{}", app.line());
        }
        for p in a.processes.iter().flatten() {
            let paused = if p.paused { " (paused)" } else { "" };
            let rosetta = if p.rosetta { " (Rosetta)" } else { "" };
            println!("{:>6.1}%  {:>8}  {:>7}  {}{paused}{rosetta}", p.cpu_percent, p.memory, p.pid, p.name);
        }
    })
}

#[derive(Serialize)]
struct Inspected {
    #[serde(flatten)]
    process: Line,
    #[serde(flatten)]
    details: Details,
}

fn inspect(pid: u32, output: &Output) -> Result<()> {
    let now = measured(true);
    let process = now.processes.iter().find(|p| p.pid == pid).ok_or_else(|| missing(&pid.to_string()))?;
    let answer = Inspected { process: Line::new(process), details: stop::inspect(process) };
    output.show(&answer, |a| {
        let (p, d) = (&a.process, &a.details);
        println!("{} (PID {}, started by {})\n{}", p.name, p.pid, p.parent, p.path);
        println!("{:.1}% CPU, {}, {} threads", p.cpu_percent, p.memory, p.threads);
        if let (Some(user), Some(system)) = (d.user_seconds, d.system_seconds) {
            println!("Processor time: {user:.1} s of its own, {system:.1} s in the system");
        }
        if let Some(files) = d.open_files {
            println!("Open {}: {files}", if cfg!(windows) { "handles" } else { "files" });
        }
        if !d.arguments.is_empty() {
            println!("Started as: {}", d.arguments.join(" "));
        }
    })
}

fn missing(who: &str) -> Error {
    Error::other(format!("Nothing called \"{who}\" is running. `ballast top --search` finds names."))
}

/// What's meant by a name or number, and what to call it. A name several
/// have needs a number.
fn find<'a>(who: &str, action: Action, now: &'a Snapshot) -> Result<(String, Vec<&'a Process>)> {
    if let Ok(pid) = who.parse::<u32>() {
        let process = now.processes.iter().find(|p| p.pid == pid).ok_or_else(|| missing(who))?;
        return Ok((format!("{} (PID {pid})", process.name()), vec![process]));
    }
    let named: Vec<_> = now.groups.iter().filter(|g| g.name.eq_ignore_ascii_case(who)).collect();
    let group = match named.as_slice() {
        [] => return Err(missing(who)),
        [one] => *one,
        many => {
            let pids: Vec<String> = many.iter().map(|g| g.primary.to_string()).collect();
            return Err(Error::other(format!("Several are called \"{who}\". Say which by PID: {}.", pids.join(", "))));
        }
    };
    let mut processes = match action {
        Action::Quit | Action::Force => stop::targets(group),
        Action::Pause | Action::Resume => group.processes.iter().filter(|p| p.can_stop()).collect(),
    };
    if processes.is_empty() {
        // It will be refused, with the reason.
        processes.extend(group.processes.first());
    }
    Ok((group.name.clone(), processes))
}

fn act(who: &str, action: Action) -> Result<()> {
    person::required()?;
    let now = measured(true);
    let (name, processes) = find(who, action, &now)?;
    // Refusals before the question, not after it.
    if !processes.iter().any(|p| p.can_stop()) {
        return stop::act(processes[0], action);
    }
    let question = match action {
        Action::Quit => format!("Quit {name}?"),
        Action::Force => format!("Force quit {name}? Unsaved changes in it may be lost."),
        Action::Pause => format!("Pause {name}? It won't respond until it's resumed."),
        Action::Resume => format!("Let {name} run again?"),
    };
    if !person::agrees(&question)? {
        println!("Nothing was changed.");
        return Ok(());
    }
    for process in &processes {
        stop::act(process, action)?;
    }
    match action {
        Action::Pause => println!("{name} is paused. `ballast top --resume \"{who}\"` lets it run again."),
        Action::Resume => println!("{name} runs again."),
        Action::Quit | Action::Force => {
            let end = Instant::now() + Duration::from_secs(5);
            let is_running = || processes.iter().any(|p| stop::is_running(p));
            while is_running() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(100));
            }
            if !is_running() {
                println!("{name} has quit.");
            } else if action == Action::Quit {
                println!(
                    "{name} was asked to quit but is still open. It may be asking about unsaved changes; --force ends it anyway."
                );
            } else {
                println!("{name} is still ending. It may be waiting for a disk.");
            }
        }
    }
    Ok(())
}

use ballast_core::health::{self, Check, State};
use ballast_core::preferences::Preferences;
use ballast_core::sync::CancelFlag;
use ballast_core::text::plain;
use ballast_core::vulnerabilities::{self, Ecosystem, Inventory};
use ballast_core::{Result, dates, paths};
use serde::Serialize;

use super::{absolute, person};
use crate::output::Output;

#[derive(clap::Args)]
pub struct Options {
    /// List the installed packages an online check for vulnerabilities would ask about
    #[arg(long)]
    vulnerabilities: bool,
    /// Send those packages' names and versions to osv.dev, after you say yes at a terminal, and show what is known about them. Never remembered
    #[arg(long, requires = "vulnerabilities")]
    send_package_names: bool,
    /// Another folder to look for lockfiles in
    #[arg(long, value_name = "FOLDER", requires = "vulnerabilities")]
    projects: Vec<String>,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    if options.vulnerabilities { check_packages(options, output) } else { check_computer(output) }
}

#[derive(Serialize)]
struct Answer {
    checked_at: String,
    storage: Vec<Check>,
    security: Vec<Check>,
}

fn check_computer(output: &Output) -> Result<()> {
    let preferences = Preferences::load()?;
    let report = health::local(preferences.low_space_threshold(), &CancelFlag::new());
    let answer = Answer { checked_at: dates::to_iso(report.date), storage: report.storage, security: report.security };
    output.show(&answer, |a| {
        for check in a.storage.iter().chain(&a.security) {
            let mark = match check.state {
                State::Passed => "ok",
                State::Attention => "LOOK",
                State::Unavailable => "?",
                State::Information => "info",
            };
            println!("{mark:>4}  {}\n      {}", plain(&check.title), plain(&check.detail));
        }
        println!("Vulnerabilities in installed packages: `ballast health --vulnerabilities`. Nothing is sent until you say so.");
    })
}

#[derive(Serialize)]
struct Packages {
    /// Names and versions went to osv.dev.
    sent: bool,
    packages: usize,
    excluded: usize,
    ecosystems: Vec<Count>,
    /// Missing until they're sent: unknown isn't "none".
    #[serde(skip_serializing_if = "Option::is_none")]
    vulnerabilities: Option<Vec<Found>>,
}

#[derive(Serialize)]
struct Count {
    ecosystem: Ecosystem,
    packages: usize,
}

#[derive(Serialize)]
struct Found {
    ecosystem: Ecosystem,
    package: String,
    version: String,
    found_in: String,
    advisory: String,
    url: String,
    upgrade: &'static str,
}

fn check_packages(options: &Options, output: &Output) -> Result<()> {
    if options.send_package_names {
        person::required()?;
    }
    let more = options.projects.iter().map(|p| absolute(p)).collect::<Result<Vec<_>>>()?;
    let inventory = Inventory::read(paths::home(), &more)?;
    let agreed = options.send_package_names && {
        let counts: Vec<String> = inventory.counts().iter().map(|(e, count)| format!("{count} {}", e.name())).collect();
        person::agrees(&format!(
            "Send {} package names and versions ({}) to osv.dev? It also sees your IP address.",
            inventory.packages.len(),
            counts.join(", ")
        ))?
    };
    let report = agreed.then(|| vulnerabilities::check(&inventory, &CancelFlag::new())).transpose()?;
    let found = |m: vulnerabilities::Match| Found {
        url: m.url(),
        ecosystem: m.package.ecosystem,
        package: m.package.name,
        version: m.package.version,
        found_in: m.package.source,
        advisory: m.advisory,
        upgrade: m.package.ecosystem.upgrade(),
    };
    let answer = Packages {
        sent: report.is_some(),
        packages: inventory.packages.len(),
        excluded: inventory.excluded,
        ecosystems: inventory.counts().into_iter().map(|(ecosystem, packages)| Count { ecosystem, packages }).collect(),
        vulnerabilities: report.map(|r| r.matches.into_iter().map(found).collect()),
    };
    output.show(&answer, |a| {
        for count in &a.ecosystems {
            println!("{:>6}  {}", count.packages, count.ecosystem.name());
        }
        println!("{:>6}  left out: private, or from somewhere OSV doesn't know", a.excluded);
        let Some(found) = &a.vulnerabilities else {
            println!(
                "Nothing was sent. With --send-package-names, Ballast asks you before sending these {} names and versions to osv.dev.",
                a.packages
            );
            return;
        };
        for v in found {
            println!("{} {} ({})\n    {}  {}", plain(&v.package), plain(&v.version), plain(&v.found_in), plain(&v.url), v.upgrade);
        }
        if found.is_empty() {
            println!("OSV knows of no vulnerability in these {} packages.", a.packages);
        } else {
            println!("{} known vulnerabilities. Each page lists the version that fixes it.", found.len());
        }
    })
}

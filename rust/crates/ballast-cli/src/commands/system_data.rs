use ballast_core::reader::Reader;
use ballast_core::system::System;
use ballast_core::system_data::{self, Part, Report};
use ballast_core::{Error, Result, format, open_deleted, paths, status};
use serde::Serialize;

use crate::output::{Output, size};

#[derive(Serialize)]
struct Answer {
    size: String,
    #[serde(flatten)]
    report: Report,
}

pub fn run(output: &Output) -> Result<()> {
    let reader = Reader::startup()?;
    let capacity = status::capacity().ok_or_else(|| Error::other("Couldn't read the disk's free space."))?;
    let report = system_data::report(
        &reader,
        System::CURRENT,
        paths::home(),
        capacity.total - capacity.free,
        system_data::volumes(),
        open_deleted::scan(open_deleted::FLOOR),
    )?;
    output.show(&Answer { size: format::bytes(report.total), report }, |a| {
        println!("System Data: {}", a.size);
        let show = |part: &Part| {
            let path = part.path.as_ref().map_or(String::new(), |p| format!("  {p}"));
            println!("{}  {}{path}\n            {}", size(part.bytes), part.name, part.detail);
        };
        a.report.folders.iter().chain(&a.report.volumes).for_each(show);
        for holder in &a.report.open_deleted {
            println!("{}  deleted, but {} ({}) still has it open", size(holder.bytes), holder.name, holder.pid);
        }
        let copies = a.report.snapshots.iter().filter(|s| system_data::is_time_machine(s)).count();
        if copies > 0 {
            println!("Time Machine keeps {copies} local snapshots. macOS removes them when it needs the space; `ballast thin-snapshots` does now.");
        }
        if !a.report.snapshot_space.is_empty() || (copies == 0 && !a.report.snapshots.is_empty()) {
            println!("{} snapshots keep older versions of files. `ballast snapshots` lists them.", a.report.snapshots.len());
        }
        a.report.snapshot_space.iter().for_each(super::snapshots::print_space);
        super::snapshots::print_unread(&a.report.snapshots_unread, "snapshots");
        if a.report.purgeable > 0 {
            println!("macOS can free {} by itself.", format::bytes(a.report.purgeable));
        }
    })
}

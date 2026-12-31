use ballast_core::open_deleted::{self, Holder};
use ballast_core::{Result, format};
use serde::Serialize;

use crate::output::{Output, size};

#[derive(Serialize)]
struct Answer {
    bytes: i64,
    size: String,
    programs: Vec<Holder>,
}

pub fn run(output: &Output) -> Result<()> {
    let programs = open_deleted::scan(open_deleted::FLOOR);
    let bytes = programs.iter().map(|p| p.bytes).sum();
    output.show(&Answer { bytes, size: format::bytes(bytes), programs }, |a| {
        for program in &a.programs {
            println!("{}  {} ({})", size(program.bytes), program.name, program.pid);
        }
        match a.programs.len() {
            _ if cfg!(windows) => println!("Windows doesn't let a file go while a program has it open."),
            0 => println!("No program of yours holds much space in deleted files."),
            _ => println!("Their space comes back once these programs quit."),
        }
    })
}

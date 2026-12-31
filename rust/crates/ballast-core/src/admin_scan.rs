//! Folders this account can't read (EACCES), measured by this same program
//! as administrator. The system asks for the password, not Ballast.
//!
//! The administrator's process only reads. The one thing it writes is its
//! answer, into an empty file the person's own process made beforehand: it
//! creates nothing, and follows no link, so nobody can point it elsewhere.
//!
//! An administrator doesn't get past macOS's privacy protection (EPERM):
//! that needs Full Disk Access.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::command::environment;
use crate::exclusions::Exclusions;
use crate::paths::{self, join};
use crate::reader::Reader;
use crate::scan::{self, IndexTarget, Job, ScanStatus};
use crate::sync::CancelFlag;
use crate::system::System;
use crate::walker::{WalkNode, WalkOptions, walk};
use crate::{Error, Result, platform};

pub const FLAG: &str = "--admin-scan";
/// A folder to leave out, given among the paths.
const SKIP: &str = "--skip=";
/// A file that exists while someone waits for the answer.
const ALIVE: &str = "--alive=";
/// Whose file the answer goes in.
const OWNER: &str = "--owner=";

#[derive(Debug, Serialize, Deserialize)]
struct Measured {
    path: String,
    nodes: Vec<WalkNode>,
}

/// What the administrator's process was asked for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Request {
    paths: Vec<String>,
    skip: Vec<String>,
    alive: Option<String>,
    owner: Option<u32>,
}

impl Request {
    fn new(arguments: &[String]) -> Self {
        let mut request = Self::default();
        for argument in arguments {
            if let Some(path) = argument.strip_prefix(SKIP) {
                request.skip.push(path.to_owned());
            } else if let Some(path) = argument.strip_prefix(ALIVE) {
                request.alive = Some(path.to_owned());
            } else if let Some(owner) = argument.strip_prefix(OWNER) {
                request.owner = owner.parse().ok();
            } else {
                request.paths.push(argument.clone());
            }
        }
        request
    }

    fn arguments(&self) -> Vec<String> {
        let skip = self.skip.iter().map(|p| format!("{SKIP}{p}"));
        let alive = self.alive.iter().map(|p| format!("{ALIVE}{p}"));
        let owner = self.owner.iter().map(|o| format!("{OWNER}{o}"));
        self.paths.iter().cloned().chain(skip).chain(alive).chain(owner).collect()
    }
}

// MARK: As administrator

/// `ballast --admin-scan <output> <folders and options…>`. Returns the exit
/// code: 2 when nobody waits for the answer any more.
pub fn serve(arguments: &[String]) -> u8 {
    let result = match arguments {
        [output, rest @ ..] => answer(output, &Request::new(rest)),
        [] => Err(Error::other("Where should the answer go?")),
    };
    match result {
        Ok(()) => 0,
        Err(Error::Cancelled) => 2,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

fn answer(output: &str, request: &Request) -> Result<()> {
    // Before the work, so a wrong file is known at once.
    let owner = request.owner.ok_or_else(|| Error::other("Whose file is the answer for?"))?;
    let file = open_answer(output, owner)?;
    let skip = Exclusions::from_fingerprint(&request.skip.join("\n"));
    let asker = request.alive.as_ref().and_then(|p| std::fs::read_to_string(paths::native(p)).ok()?.parse().ok());
    let is_gone = || {
        request.alive.as_ref().is_some_and(|p| !paths::exists(p)) || asker.is_some_and(|id| !platform::is_running(id))
    };
    let options = WalkOptions { skip: &skip, cancelled: &is_gone, ..WalkOptions::default() };
    let mut results = Vec::new();
    for path in &request.paths {
        if is_gone() {
            return Err(Error::Cancelled);
        }
        let mut nodes = Vec::new();
        let walked = walk(path, &options, |node| {
            nodes.push(node);
            Ok(())
        });
        match walked {
            Ok(()) => results.push(Measured { path: path.clone(), nodes }),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(_) => {}
        }
    }
    let mut writer = BufWriter::new(file);
    plist::to_writer_binary(&mut writer, &results).map_err(|e| Error::other(e.to_string()))?;
    Ok(writer.flush()?)
}

/// Only an empty, ordinary file with one name, belonging to `owner`. Not
/// created when missing.
#[cfg(unix)]
fn open_answer(path: &str, owner: u32) -> Result<File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    // Not waiting, in case it's a pipe.
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let file = std::fs::OpenOptions::new().write(true).custom_flags(flags).open(path)?;
    let info = file.metadata()?;
    if info.is_file() && info.nlink() == 1 && info.uid() == owner && info.len() == 0 {
        Ok(file)
    } else {
        Err(Error::other("The file for the answer isn't the one that was made for it."))
    }
}

#[cfg(not(unix))]
fn open_answer(_: &str, _: u32) -> Result<File> {
    Err(Error::other(WINDOWS))
}

// MARK: As the person

const WINDOWS: &str = "On Windows an elevated terminal does this: right-click Start, choose Terminal (Admin), and run \
    `ballast scan --full` there. It may then read folders that are locked to your account, and it still only reads. \
    Ballast never asks to be elevated itself.";

/// Measures every folder the index couldn't read for want of permission, and
/// puts them in. Returns how many were measured. `at_terminal` lets the
/// password be typed there.
pub fn measure_locked(target: &IndexTarget, at_terminal: bool, job: &Job) -> Result<usize> {
    if System::CURRENT == System::Windows {
        return Err(Error::other(WINDOWS));
    }
    let reader = Reader::of(target)?;
    let locked = reader.locked(true)?;
    let paths: Vec<String> = locked.iter().filter(|p| paths::is_exact(p)).map(|p| target.on_volume(p)).collect();
    // What the index was built without stays out.
    let skip = Exclusions::from_fingerprint(&reader.db.meta("excluded")?.unwrap_or_default());
    drop(reader);
    if paths.is_empty() {
        return Ok(0);
    }
    (job.report)(ScanStatus { title: "Waiting for the administrator's password".into(), walk: None });
    let results = run(&paths, &skip, at_terminal, &job.cancel)?;
    scan::graft(target, &results, job)?;
    Ok(results.len())
}

/// What the person's process keeps for one scan, in a folder only they can
/// open. Dropping it also tells the other process to stop.
struct Exchange {
    folder: String,
    output: String,
    alive: String,
    errors: String,
    /// The answer is read from here, never by opening the path again.
    answer: File,
}

impl Exchange {
    fn new() -> io::Result<Self> {
        use std::hash::{BuildHasher, Hasher, RandomState};
        let temporary =
            paths::from_native(&std::env::temp_dir()).ok_or_else(|| io::Error::other("no temporary folder"))?;
        let folder = join(&temporary, &format!("ballast-admin-{:016x}", RandomState::new().build_hasher().finish()));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(paths::native(&folder))?;
        let [output, alive, errors] = ["answer.plist", "alive", "errors"].map(|name| join(&folder, name));
        let answer =
            std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(paths::native(&output))?;
        std::fs::write(paths::native(&alive), std::process::id().to_string())?;
        Ok(Self { folder, output, alive, errors, answer })
    }

    fn read(&self) -> Result<Vec<Measured>> {
        if !is_ours_alone(&self.answer)? {
            return Err(Error::other("The administrator scan's answer was tampered with, so it wasn't used."));
        }
        plist::from_reader(BufReader::new(&self.answer)).map_err(|e| Error::other(e.to_string()))
    }
}

impl Drop for Exchange {
    fn drop(&mut self) {
        for path in [&self.alive, &self.output, &self.errors] {
            let _ = std::fs::remove_file(paths::native(path));
        }
        let _ = std::fs::remove_dir(paths::native(&self.folder));
    }
}

#[cfg(unix)]
fn is_ours_alone(file: &File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let info = file.metadata()?;
    Ok(info.is_file() && info.nlink() == 1 && info.uid() == platform::user_id())
}

#[cfg(not(unix))]
fn is_ours_alone(_: &File) -> io::Result<bool> {
    Ok(false)
}

fn run(
    paths: &[String],
    skip: &Exclusions,
    at_terminal: bool,
    cancel: &CancelFlag,
) -> Result<Vec<(String, Vec<WalkNode>)>> {
    let program = std::env::current_exe().ok().and_then(|p| paths::from_native(&p));
    let program = program.ok_or_else(|| Error::other("Ballast can't find its own program."))?;
    let exchange = Exchange::new()?;
    let request = Request {
        paths: paths.to_vec(),
        skip: skip.paths().iter().cloned().collect(),
        alive: Some(exchange.alive.clone()),
        owner: Some(platform::user_id()),
    };
    let mut line = vec![program, FLAG.to_owned(), exchange.output.clone()];
    line.extend(request.arguments());
    let has = |tool: &str| environment::find(tool).is_some();
    let line = as_administrator(System::CURRENT, &line, at_terminal, has).ok_or_else(|| {
        Error::other("Neither sudo nor pkexec is installed, so there's no way to ask for permission.")
    })?;

    // Not through `command::Run`: sudo asks at this terminal, so it has to
    // stay in the foreground, and people type at their own pace.
    let mut command = Command::new(&line[0]);
    command.args(&line[1..]).stdout(Stdio::null());
    let is_sudo = line[0] == "sudo";
    if !is_sudo {
        // A file: a pipe nobody reads could fill up and block it.
        command.stdin(Stdio::null()).stderr(File::create(paths::native(&exchange.errors))?);
    }
    let mut child = command.spawn()?;
    let status = wait(&mut child, &exchange, cancel)?;
    if !status.success() {
        let message = std::fs::read_to_string(paths::native(&exchange.errors)).unwrap_or_default();
        // osascript's "User canceled." and pkexec's dismissed prompt.
        if message.contains("(-128)") || (!is_sudo && status.code() == Some(126)) || status.code() == Some(2) {
            return Err(Error::Cancelled);
        }
        return Err(Error::other(format!("The administrator scan didn't work. {}", message.trim()).trim_end()));
    }
    // Only what was asked for goes in the index.
    let results = exchange.read()?.into_iter().filter(|m| paths.contains(&m.path));
    Ok(results.map(|m| (m.path, m.nodes)).collect())
}

fn wait(child: &mut Child, exchange: &Exchange, cancel: &CancelFlag) -> Result<ExitStatus> {
    while !cancel.is_set() {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Without the file the administrator's process stops by itself; this
    // account may not be allowed to stop it.
    let _ = std::fs::remove_file(paths::native(&exchange.alive));
    let _ = child.kill();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) && child.try_wait()?.is_none() {
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(Error::Cancelled)
}

/// `line` run by whatever asks for an administrator's password here.
fn as_administrator(
    system: System,
    line: &[String],
    at_terminal: bool,
    has: impl Fn(&str) -> bool,
) -> Option<Vec<String>> {
    let words = |start: &[&str]| start.iter().map(|w| (*w).to_owned()).chain(line.iter().cloned()).collect();
    match system {
        System::Mac => {
            let quoted: Vec<String> = line.iter().map(|word| format!("'{}'", word.replace('\'', r"'\''"))).collect();
            let command = quoted.join(" ").replace('\\', r"\\").replace('"', "\\\"");
            let script = format!("do shell script \"{command}\" with administrator privileges");
            Some(vec!["/usr/bin/osascript".into(), "-e".into(), script])
        }
        System::Linux if at_terminal && has("sudo") => Some(words(&["sudo", "--"])),
        System::Linux if has("pkexec") => Some(words(&["pkexec"])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &[&str]) -> Vec<String> {
        text.iter().map(|w| (*w).to_owned()).collect()
    }

    #[test]
    fn a_request_survives_its_arguments() {
        let request = Request {
            paths: words(&["/a b", "/c"]),
            skip: words(&["/a b/x=y"]),
            alive: Some("/t/alive".into()),
            owner: Some(501),
        };
        assert_eq!(request.arguments(), ["/a b", "/c", "--skip=/a b/x=y", "--alive=/t/alive", "--owner=501"]);
        assert_eq!(Request::new(&request.arguments()), request);
    }

    #[test]
    fn the_password_is_asked_for_by_the_system() {
        let line = words(&["/b", "it's \"$HOME\" \\"]);
        let of = |system, at_terminal, tools: &'static [&str]| {
            as_administrator(system, &line, at_terminal, |t| tools.contains(&t))
        };
        assert_eq!(
            of(System::Mac, true, &[]).unwrap()[2],
            r#"do shell script "'/b' 'it'\\''s \"$HOME\" \\'" with administrator privileges"#
        );
        assert_eq!(of(System::Linux, true, &["sudo", "pkexec"]).unwrap()[..3], words(&["sudo", "--", "/b"]));
        assert_eq!(of(System::Linux, false, &["sudo", "pkexec"]).unwrap()[..2], words(&["pkexec", "/b"]));
        assert_eq!(of(System::Linux, false, &["sudo"]), None);
        assert_eq!(of(System::Windows, true, &["sudo"]), None);
    }

    #[cfg(unix)]
    mod unix {
        use std::os::unix::fs::{PermissionsExt, symlink};

        use super::*;

        fn sandbox() -> (tempfile::TempDir, String) {
            let dir = tempfile::tempdir().unwrap();
            let root = paths::canonical(dir.path().to_str().unwrap());
            std::fs::create_dir_all(join(&root, "tree/skipped")).unwrap();
            std::fs::write(join(&root, "tree/file"), vec![1; 20_000]).unwrap();
            std::fs::write(join(&root, "tree/skipped/file"), vec![1; 20_000]).unwrap();
            (dir, root)
        }

        #[test]
        fn the_answer_comes_back_through_a_file_of_our_own() {
            let (_dir, root) = sandbox();
            let exchange = Exchange::new().unwrap();
            let mode = std::fs::metadata(&exchange.folder).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
            let request = Request {
                paths: vec![join(&root, "tree"), join(&root, "nowhere")],
                skip: vec![join(&root, "tree/skipped")],
                alive: Some(exchange.alive.clone()),
                owner: Some(platform::user_id()),
            };
            answer(&exchange.output, &request).unwrap();
            let results = exchange.read().unwrap();
            assert_eq!(results[0].path, join(&root, "tree"));
            assert_eq!((results[0].nodes.len(), results[0].nodes[0].files), (1, 1));
            let folder = exchange.folder.clone();
            drop(exchange);
            assert!(!paths::exists(&folder), "nothing is left behind");
        }

        #[test]
        fn only_the_file_made_for_it_is_written() {
            let (_dir, root) = sandbox();
            let me = platform::user_id();
            let at = |name: &str| join(&root, name);
            assert!(open_answer(&at("missing"), me).is_err());
            assert!(!paths::exists(&at("missing")), "it's never created");
            std::fs::write(at("precious"), "").unwrap();
            symlink(at("precious"), at("link")).unwrap();
            assert!(open_answer(&at("link"), me).is_err());
            assert!(open_answer(&at("tree"), me).is_err());
            assert!(open_answer(&at("tree/file"), me).is_err(), "not empty");
            assert!(open_answer(&at("precious"), me + 1).is_err());
            assert!(open_answer(&at("precious"), me).is_ok());
            std::fs::hard_link(at("precious"), at("second")).unwrap();
            assert!(open_answer(&at("precious"), me).is_err());
        }

        #[test]
        fn a_tampered_answer_is_not_read() {
            let exchange = Exchange::new().unwrap();
            let other = format!("{}.linked", exchange.folder);
            std::fs::hard_link(&exchange.output, &other).unwrap();
            let read = exchange.read();
            std::fs::remove_file(&other).unwrap();
            assert!(read.unwrap_err().to_string().contains("tampered"));
        }

        #[test]
        fn it_stops_once_nobody_waits() {
            let (_dir, root) = sandbox();
            let exchange = Exchange::new().unwrap();
            let request = Request {
                paths: vec![join(&root, "tree")],
                alive: Some(exchange.alive.clone()),
                owner: Some(platform::user_id()),
                ..Request::default()
            };
            let mut child = Command::new("true").spawn().unwrap();
            let gone = child.id();
            child.wait().unwrap();
            std::fs::write(&exchange.alive, gone.to_string()).unwrap();
            assert!(matches!(answer(&exchange.output, &request), Err(Error::Cancelled)));
            std::fs::remove_file(&exchange.alive).unwrap();
            assert!(matches!(answer(&exchange.output, &request), Err(Error::Cancelled)));
            assert_eq!(std::fs::metadata(&exchange.output).unwrap().len(), 0);
        }
    }
}

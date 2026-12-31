//! Runs external tools without a shell: arguments are passed as given, stdin
//! is closed (a password prompt fails instead of hanging) unless there's input
//! to give, output is drained
//! as it arrives, every run has a deadline, and stopping a run takes the
//! tool's child processes with it.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::paths;
use crate::sync::CancelFlag;

/// What a finished command produced. Output is kept as bytes; decoding is
/// lossy, so odd bytes never fail a read.
#[derive(Debug, Clone, Default)]
pub struct Output {
    pub status: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Output beyond the limit was dropped.
    pub truncated: bool,
}

impl Output {
    pub fn succeeded(&self) -> bool {
        self.status == 0
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    pub fn errors(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
    /// The end of stderr (or of stdout when that's empty): the part of a
    /// failing tool's output that usually says what went wrong.
    pub fn tail(&self) -> String {
        let source = if self.stderr.trim_ascii().is_empty() { &self.stdout } else { &self.stderr };
        String::from_utf8_lossy(&source[source.len().saturating_sub(500)..]).trim().to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    #[error("Couldn't start {tool}: {detail}")]
    Launch { tool: String, detail: String },
    #[error("{tool} didn't finish within {} and was stopped.", duration(*.after))]
    TimedOut { tool: String, after: Duration },
    #[error("{tool} was cancelled.")]
    Cancelled { tool: String },
}

fn duration(after: Duration) -> String {
    let seconds = after.as_secs().max(1);
    if seconds < 60 {
        crate::system::plural(seconds as usize, "second")
    } else {
        crate::system::plural(seconds as usize / 60, "minute")
    }
}

/// Held by the one that's running: what it ignores is set for all of Ballast.
static ATTENDED: Mutex<()> = Mutex::new(());

/// One run of one tool.
#[derive(Debug, Clone)]
pub struct Run {
    program: String,
    arguments: Vec<String>,
    environment: Option<BTreeMap<String, String>>,
    directory: Option<String>,
    input: Option<Vec<u8>>,
    timeout: Duration,
    limit: usize,
    cancel: CancelFlag,
    background: bool,
    attended: bool,
    is_shell: bool,
}

impl Run {
    pub fn new<S: Into<String>>(program: impl Into<String>, arguments: impl IntoIterator<Item = S>) -> Self {
        Self {
            program: program.into(),
            arguments: arguments.into_iter().map(Into::into).collect(),
            environment: None,
            directory: None,
            input: None,
            timeout: Duration::from_secs(30),
            limit: 64 << 20,
            cancel: CancelFlag::new(),
            background: false,
            attended: false,
            is_shell: false,
        }
    }

    /// A whole command line, for the cleanup commands Ballast knows. Never
    /// for text that came from a file name or another program.
    pub fn shell(command: &str) -> Self {
        let mut run = if cfg!(windows) {
            Self::new("cmd", ["/D", "/S", "/C", command])
        } else {
            Self::new(if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" }, ["-c", command])
        };
        run.is_shell = true;
        run
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
    pub fn directory(mut self, directory: impl Into<String>) -> Self {
        self.directory = Some(directory.into());
        self
    }
    /// What the tool reads on stdin.
    pub fn input(mut self, bytes: Vec<u8>) -> Self {
        self.input = Some(bytes);
        self
    }
    /// Replaces the whole environment. Without it, `environment::tools()`.
    pub fn environment(mut self, environment: BTreeMap<String, String>) -> Self {
        self.environment = Some(environment);
        self
    }
    pub fn limit(mut self, bytes: usize) -> Self {
        self.limit = bytes;
        self
    }
    pub fn cancel(mut self, cancel: &CancelFlag) -> Self {
        self.cancel = cancel.clone();
        self
    }
    /// Runs behind everything else.
    pub fn background(mut self) -> Self {
        self.background = true;
        self
    }

    /// For a tool that asks a person something, and mustn't be stopped halfway:
    /// it stays in this terminal's foreground, where its question can be
    /// answered, and has as long as it needs. Neither the deadline nor
    /// `cancel` stops it, nor Control-C or a closed terminal, and Ballast
    /// waits for it all the same.
    pub fn attended(mut self) -> Self {
        self.attended = true;
        self
    }

    fn tool(&self) -> String {
        let program = paths::normalize_separators(&self.program);
        paths::name(&program).to_owned()
    }

    /// Waits for the tool. A tool that ran and failed is an `Ok` with a
    /// status; only a tool that couldn't run or had to be stopped is an error.
    pub fn output(&self) -> Result<Output, CommandError> {
        if self.cancel.is_set() {
            return Err(CommandError::Cancelled { tool: self.tool() });
        }
        let environment = self.environment.clone().unwrap_or_else(environment::tools);
        // Looked up on the environment's PATH, not on this process's own.
        let path = environment.get("PATH").cloned().unwrap_or_default();
        let missing =
            || CommandError::Launch { tool: self.tool(), detail: "it isn't installed, or isn't on your PATH".into() };
        let program = environment::locate(&self.program, &path).ok_or_else(missing)?;
        let mut command = Command::new(paths::native(&program));
        system::pass(&mut command, &self.arguments, self.is_shell);
        command.env_clear().envs(&environment);
        let stdin = if self.input.is_some() { Stdio::piped() } else { Stdio::null() };
        command.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(directory) = &self.directory {
            command.current_dir(paths::native(directory));
        }
        system::prepare(&mut command, self.background, self.attended);
        // From before it starts, so it ignores them too.
        let _ignored = self.attended.then(|| {
            let one = ATTENDED.lock().unwrap_or_else(PoisonError::into_inner);
            (system::Ignored::new(), one)
        });
        let mut child =
            command.spawn().map_err(|e| CommandError::Launch { tool: self.tool(), detail: e.to_string() })?;

        if let (Some(mut pipe), Some(input)) = (child.stdin.take(), self.input.clone()) {
            // Fails when the tool stops reading, which its status then says.
            std::thread::spawn(move || {
                system::survive_closing(&pipe);
                pipe.write_all(&input)
            });
        }
        let room = Arc::new(Mutex::new((self.limit, false)));
        let stdout = drain(child.stdout.take(), &room);
        let stderr = drain(child.stderr.take(), &room);
        let status = self.wait(&mut child)?;
        // Usually both pipes are at end of file by now. A grandchild that
        // kept them open mustn't hold up the result.
        let deadline = Instant::now() + Duration::from_secs(1);
        let (stdout, stderr) = (collect(&stdout, deadline), collect(&stderr, deadline));
        let truncated = room.lock().unwrap().1;
        Ok(Output { status: status.code().unwrap_or(-1), stdout, stderr, truncated })
    }

    fn wait(&self, child: &mut Child) -> Result<ExitStatus, CommandError> {
        if self.attended {
            return child.wait().map_err(|e| CommandError::Launch { tool: self.tool(), detail: e.to_string() });
        }
        let start = Instant::now();
        let mut pause = Duration::from_millis(2);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status),
                Ok(None) => {}
                Err(e) => return Err(CommandError::Launch { tool: self.tool(), detail: e.to_string() }),
            }
            let error = if self.cancel.is_set() {
                Some(CommandError::Cancelled { tool: self.tool() })
            } else {
                let late = start.elapsed() >= self.timeout;
                late.then(|| CommandError::TimedOut { tool: self.tool(), after: self.timeout })
            };
            if let Some(error) = error {
                stop(child);
                return Err(error);
            }
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(50));
        }
    }
}

/// Asks the tool and everything it started to stop, then makes them.
fn stop(child: &mut Child) {
    system::terminate(child, false);
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    system::terminate(child, true);
    let _ = child.wait();
}

fn drain(pipe: Option<impl Read + Send + 'static>, room: &Arc<Mutex<(usize, bool)>>) -> Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    let room = room.clone();
    if let Some(mut pipe) = pipe {
        std::thread::spawn(move || {
            let mut buffer = vec![0; 32 << 10];
            while let Ok(count) = pipe.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                let mut room = room.lock().unwrap();
                let kept = count.min(room.0);
                room.0 -= kept;
                room.1 |= kept < count;
                drop(room);
                if kept > 0 && sender.send(buffer[..kept].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    receiver
}

fn collect(pipe: &Receiver<Vec<u8>>, deadline: Instant) -> Vec<u8> {
    let mut all = Vec::new();
    while let Ok(part) = pipe.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        all.extend(part);
    }
    all
}

#[cfg(unix)]
mod system {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, ChildStdin, Command};

    /// While there, what ends everything at a terminal is ignored. Programs
    /// started meanwhile ignore it as well.
    pub struct Ignored([(i32, libc::sighandler_t); 3]);

    impl Ignored {
        pub fn new() -> Self {
            // SAFETY: ignoring a signal runs no code of ours.
            Self([libc::SIGINT, libc::SIGQUIT, libc::SIGHUP].map(|s| (s, unsafe { libc::signal(s, libc::SIG_IGN) })))
        }
    }

    impl Drop for Ignored {
        fn drop(&mut self) {
            for (signal, before) in self.0.into_iter().filter(|(_, before)| *before != libc::SIG_ERR) {
                // SAFETY: what was there before.
                unsafe { libc::signal(signal, before) };
            }
        }
    }

    pub fn pass(command: &mut Command, arguments: &[String], _is_shell: bool) {
        command.args(arguments);
    }

    pub fn prepare(command: &mut Command, background: bool, attended: bool) {
        // A group of its own, so a stop reaches what the tool started too.
        // One that isn't the foreground can't ask at the terminal.
        if !attended {
            command.process_group(0);
        }
        if background {
            // SAFETY: setpriority is async-signal-safe and only lowers.
            unsafe {
                command.pre_exec(|| {
                    libc::setpriority(libc::PRIO_PROCESS, 0, 15);
                    Ok(())
                });
            }
        }
    }

    /// Writing to a tool that stopped reading is an error then, instead of
    /// the end of this process. The command line lets SIGPIPE end it, for
    /// `ballast list | head`. Call it on the thread that writes.
    pub fn survive_closing(pipe: &ChildStdin) {
        // macOS sends the signal to the whole process, so a thread can't
        // keep it off, but a pipe can.
        #[cfg(target_os = "macos")]
        // SAFETY: the pipe is open for as long as it's borrowed.
        unsafe {
            libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(pipe), libc::F_SETNOSIGPIPE, 1);
        }
        #[cfg(not(target_os = "macos"))]
        // SAFETY: the set is initialized before use, and only this thread's
        // mask changes.
        unsafe {
            let _ = pipe;
            let mut set = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGPIPE);
            libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        }
    }

    pub fn terminate(child: &Child, force: bool) {
        let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
        // SAFETY: the child hasn't been waited for, so its id is still its own.
        unsafe { libc::killpg(child.id() as i32, signal) };
    }
}

#[cfg(windows)]
mod system {
    use std::os::windows::process::CommandExt;
    use std::process::{Child, ChildStdin, Command, Stdio};

    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

    pub fn survive_closing(_pipe: &ChildStdin) {}

    /// While there, Control-C is ignored. Programs started meanwhile ignore it
    /// as well.
    pub struct Ignored;

    impl Ignored {
        pub fn new() -> Self {
            // SAFETY: with no handler it only sets whether Control-C counts.
            unsafe { SetConsoleCtrlHandler(None, 1) };
            Self
        }
    }

    impl Drop for Ignored {
        fn drop(&mut self) {
            // SAFETY: as above.
            unsafe { SetConsoleCtrlHandler(None, 0) };
        }
    }

    /// cmd takes the line between the outer quotes as it is; the usual
    /// escaping would turn the quotes inside it into `\"`.
    pub fn pass(command: &mut Command, arguments: &[String], is_shell: bool) {
        match arguments.split_last() {
            Some((line, options)) if is_shell => {
                command.args(options).raw_arg(format!("\"{line}\""));
            }
            _ => {
                command.args(arguments);
            }
        }
    }

    pub fn prepare(command: &mut Command, background: bool, _attended: bool) {
        command.creation_flags(CREATE_NO_WINDOW | if background { BELOW_NORMAL_PRIORITY_CLASS } else { 0 });
    }

    pub fn terminate(child: &mut Child, _force: bool) {
        // Windows has no process groups to signal; taskkill walks the tree.
        let id = child.id().to_string();
        let tree = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &id])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if !tree.is_ok_and(|s| s.success()) {
            let _ = child.kill();
        }
    }
}

/// The environment tools run with.
pub mod environment {
    use super::*;

    const FALLBACK: &str = if cfg!(windows) {
        "C:/Windows/System32;C:/Windows;C:/Windows/System32/WindowsPowerShell/v1.0"
    } else {
        "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
    };
    const SEPARATOR: char = if cfg!(windows) { ';' } else { ':' };

    fn inherited() -> BTreeMap<String, String> {
        // Windows spells it "Path", and looks variables up in any case.
        std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .map(|(k, v)| if k.eq_ignore_ascii_case("PATH") { ("PATH".to_owned(), v) } else { (k, v) })
            .collect()
    }

    /// This process's PATH with the usual tool folders added. A scheduled
    /// run starts with a bare PATH, so there the login shell is asked once.
    pub fn path() -> &'static str {
        static PATH: OnceLock<String> = OnceLock::new();
        PATH.get_or_init(|| {
            let own = inherited().remove("PATH").unwrap_or_default();
            let from_terminal = std::env::var_os("TERM").is_some() || cfg!(windows);
            let shell = if from_terminal { None } else { ask_login_shell() };
            merge(shell.as_deref().unwrap_or(&own), &user_tool_folders(paths::home()))
        })
    }

    #[cfg(unix)]
    fn ask_login_shell() -> Option<String> {
        let shell = std::env::var("SHELL").ok().filter(|s| s.starts_with('/'));
        let shell =
            shell.unwrap_or_else(|| if cfg!(target_os = "macos") { "/bin/zsh".into() } else { "/bin/sh".into() });
        let mut environment = diagnostics();
        environment.insert("PATH".into(), FALLBACK.into());
        let output = Run::new(shell, ["-lc", r#"printf %s "$PATH""#])
            .environment(environment)
            .timeout(Duration::from_secs(3))
            .limit(64 << 10)
            .output()
            .ok()?;
        // Whatever the profile printed comes before it.
        output.succeeded().then(|| output.text().lines().last().unwrap_or("").to_owned())
    }

    #[cfg(not(unix))]
    fn ask_login_shell() -> Option<String> {
        None
    }

    /// Absolute folders from `path`, then the fallback's, then `extras`.
    pub fn merge(path: &str, extras: &[String]) -> String {
        let mut folders: Vec<&str> = Vec::new();
        for folder in path.split(SEPARATOR).chain(FALLBACK.split(SEPARATOR)).chain(extras.iter().map(String::as_str)) {
            if Path::new(folder).is_absolute() && !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        folders.join(&SEPARATOR.to_string())
    }

    /// Per-user tool folders that installers add only to an interactive
    /// shell's PATH. They come last, so the shell's own choices win.
    fn user_tool_folders(home: &str) -> Vec<String> {
        let mut folders: Vec<String> = [
            ".bun/bin",
            ".cargo/bin",
            "go/bin",
            ".local/bin",
            "Library/pnpm",
            ".local/share/pnpm",
            ".deno/bin",
            ".volta/bin",
            ".orbstack/bin",
        ]
        .iter()
        .map(|f| paths::join(home, f))
        .collect();
        // nvm: the newest installed node, enough for `npm cache clean`.
        let nvm = paths::join(home, ".nvm/versions/node");
        let version =
            |name: &str| -> Option<Vec<u64>> { name.strip_prefix('v')?.split('.').map(|p| p.parse().ok()).collect() };
        let newest =
            std::fs::read_dir(&nvm).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
        if let Some(newest) = newest.filter(|n| version(n).is_some()).max_by_key(|n| version(n)) {
            folders.push(format!("{nvm}/{newest}/bin"));
        }
        folders.retain(|f| Path::new(f).is_dir());
        folders
    }

    /// For developer tools: brew, git, go, npm… kept from updating
    /// themselves, asking questions or reporting usage.
    pub fn tools() -> BTreeMap<String, String> {
        let mut environment = inherited();
        environment.insert("PATH".into(), path().to_owned());
        // A run started inside a repository must not act on that one.
        environment.retain(|key, _| !key.starts_with("GIT_"));
        for (key, value) in [
            ("HOMEBREW_NO_AUTO_UPDATE", "1"),
            ("HOMEBREW_NO_ENV_HINTS", "1"),
            ("HOMEBREW_NO_ANALYTICS", "1"),
            ("HOMEBREW_NO_INSTALL_CLEANUP", "1"),
            // Otherwise `brew cleanup` also uninstalls dependencies nothing
            // needs, which no preview listed.
            ("HOMEBREW_NO_AUTOREMOVE", "1"),
            ("NONINTERACTIVE", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            // Looking at a repository mustn't write its index.
            ("GIT_OPTIONAL_LOCKS", "0"),
        ] {
            environment.insert(key.into(), value.into());
        }
        environment
    }

    /// For the system's own diagnostic tools: a fixed language, so their
    /// output can be matched.
    pub fn diagnostics() -> BTreeMap<String, String> {
        let mut environment = BTreeMap::new();
        for key in [
            "USER",
            "LOGNAME",
            "TMPDIR",
            "SystemRoot",
            "SystemDrive",
            "USERPROFILE",
            "TEMP",
            "XDG_RUNTIME_DIR",
            "DBUS_SESSION_BUS_ADDRESS",
        ] {
            if let Ok(value) = std::env::var(key) {
                environment.insert(key.to_owned(), value);
            }
        }
        environment.insert("PATH".into(), FALLBACK.into());
        environment.insert("HOME".into(), paths::home().into());
        environment.insert("LC_ALL".into(), "C".into());
        environment.insert("LANG".into(), "C".into());
        for key in ["HOMEBREW_NO_AUTO_UPDATE", "HOMEBREW_NO_ANALYTICS", "HOMEBREW_NO_AUTOREMOVE"] {
            environment.insert(key.into(), "1".into());
        }
        environment
    }

    /// Where `tool` lives on `path`. Names with a slash are checked as given.
    pub fn locate(tool: &str, path: &str) -> Option<String> {
        let tool = paths::normalize_separators(tool);
        let candidates = |base: String| -> Option<String> {
            // npm is npm.cmd on Windows, git is git.exe.
            let endings: &[&str] = if !cfg!(windows) || Path::new(&base).extension().is_some() {
                &[""]
            } else {
                &[".exe", ".cmd", ".bat"]
            };
            endings.iter().map(|e| format!("{base}{e}")).find(|p| is_executable(p))
        };
        if tool.contains('/') {
            return candidates(tool.into_owned());
        }
        path.split(SEPARATOR)
            .filter(|f| !f.is_empty())
            .find_map(|folder| candidates(paths::join(&paths::normalize_separators(folder), &tool)))
    }

    /// `tool` on the PATH tools run with.
    pub fn find(tool: &str) -> Option<String> {
        locate(tool, path())
    }

    fn is_executable(path: &str) -> bool {
        let Ok(info) = std::fs::metadata(paths::native(path)) else { return false };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            info.is_file() && info.permissions().mode() & 0o111 != 0
        }
        #[cfg(not(unix))]
        {
            info.is_file()
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Run {
        Run::new("/bin/sh", ["-c", script])
    }

    #[test]
    fn collects_output_status_and_the_end_of_errors() {
        let output = sh("echo out; echo oops >&2; exit 3").output().unwrap();
        assert_eq!((output.status, output.text().as_str(), output.tail().as_str()), (3, "out\n", "oops"));
        assert!(!output.succeeded() && !output.truncated);
    }

    #[test]
    fn input_is_read_to_its_end_and_need_not_be() {
        assert_eq!(sh("wc -c").input(vec![b'x'; 300_000]).output().unwrap().text().trim(), "300000");
        // As the command line has it: a tool that doesn't read isn't the end.
        // SAFETY: nothing else in these tests depends on it.
        let before = unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
        assert!(sh("true").input(vec![b'x'; 300_000]).output().unwrap().succeeded());
        // SAFETY: as above.
        unsafe { libc::signal(libc::SIGPIPE, before) };
    }

    #[test]
    fn a_chatty_tool_cannot_block_and_the_limit_holds() {
        let output = sh("head -c 3000000 /dev/zero; head -c 3000000 /dev/zero >&2").limit(1_000_000).output().unwrap();
        assert!(output.succeeded() && output.truncated);
        assert_eq!(output.stdout.len() + output.stderr.len(), 1_000_000);
    }

    #[test]
    fn a_deadline_stops_the_tool_and_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("late");
        let start = Instant::now();
        let run =
            sh(&format!("(sleep 1.5; touch '{}') & sleep 20", marker.display())).timeout(Duration::from_millis(200));
        assert!(matches!(run.output(), Err(CommandError::TimedOut { .. })));
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1700));
        assert!(!marker.exists());
    }

    #[test]
    fn cancelling_stops_it_and_a_missing_tool_says_so() {
        let cancel = CancelFlag::new();
        let run = sh("sleep 20").cancel(&cancel);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                cancel.set();
            });
            assert!(matches!(run.output(), Err(CommandError::Cancelled { .. })));
        });
        let missing = Run::new("ballast-no-such-tool", [""; 0]).output().unwrap_err();
        assert!(missing.to_string().contains("isn't installed"));
    }

    /// Both would end here without it: this process, and the shell.
    #[test]
    fn control_c_leaves_an_attended_tool_and_ballast_alone() {
        let all = "for signal in INT QUIT HUP; do kill -$signal $PPID; kill -$signal $$; done; echo there";
        assert_eq!(sh(all).attended().output().unwrap().text(), "there\n");
        let _one = ATTENDED.lock().unwrap();
        // SAFETY: it's put back right after.
        let quit = |action| unsafe { libc::signal(libc::SIGQUIT, action) };
        let before = quit(libc::SIG_DFL);
        drop(system::Ignored::new());
        assert_eq!(quit(before), libc::SIG_DFL, "it counts again afterwards");
    }

    #[test]
    fn a_background_child_holding_the_pipe_does_not_hold_the_result() {
        let start = Instant::now();
        assert_eq!(sh("sleep 6 & echo done").output().unwrap().text(), "done\n");
        assert!(start.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn paths_are_merged_in_order_and_tools_found() {
        let merged = environment::merge("/mine:relative:/usr/bin", &["/extra".into()]);
        assert!(merged.starts_with("/mine:/usr/bin:/opt/homebrew/bin") && merged.ends_with(":/extra"));
        assert_eq!(environment::locate("sh", "/nowhere:/bin").as_deref(), Some("/bin/sh"));
        assert!(
            environment::tools()
                .keys()
                .all(|k| !k.starts_with("GIT_") || k == "GIT_TERMINAL_PROMPT" || k == "GIT_OPTIONAL_LOCKS")
        );
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn quotes_in_a_command_line_reach_the_tool() {
        assert_eq!(Run::shell("echo \"a b\" c").output().unwrap().text().trim(), "\"a b\" c");
    }
}

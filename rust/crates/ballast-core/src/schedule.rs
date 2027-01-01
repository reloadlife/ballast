//! The two runs nobody starts by hand: the daily auto-clean and the hourly
//! look at free space. Each system's own scheduler starts them, so nothing
//! of Ballast stays running, and only once a person turned them on.
//!
//! On macOS they're the app's launch agents, under the same names: there is
//! one of each, whoever installed it.

#[cfg(test)]
mod tests;

use crate::autoclean::Settings;
use crate::command::{Run, environment};
use crate::paths::{self, join};
use crate::preferences::Preferences;
use crate::system::System;
use crate::{Error, Result, platform, storage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    /// Every day at 12:30.
    AutoClean,
    /// Every hour.
    SpaceCheck,
}

impl Task {
    pub const ALL: [Self; 2] = [Self::AutoClean, Self::SpaceCheck];

    /// What the program is started with; the app takes the same.
    pub fn argument(self) -> &'static str {
        match self {
            Self::AutoClean => "--auto-clean",
            Self::SpaceCheck => "--check-space",
        }
    }
    fn short_name(self) -> &'static str {
        match self {
            Self::AutoClean => "autoclean",
            Self::SpaceCheck => "spacecheck",
        }
    }
    fn about(self) -> &'static str {
        match self {
            Self::AutoClean => "Cleans build folders of unused projects, by your Ballast rules",
            Self::SpaceCheck => "Warns when free space runs low",
        }
    }
}

type Tool<'a> = Box<dyn Fn(&[&str]) -> Result<String, String> + 'a>;

/// Where scheduled runs are kept, and how the scheduler is told.
pub struct Scheduler<'a> {
    system: System,
    /// ~/Library/LaunchAgents, or systemd's folder for this user's units.
    folder: String,
    logs: String,
    program: String,
    /// What the program needs to find the same folders as now.
    environment: Vec<(String, String)>,
    user: u32,
    /// After the usual names; empty but for tests that use the real scheduler.
    suffix: &'static str,
    tool: Tool<'a>,
}

impl Scheduler<'static> {
    /// None when Ballast keeps its files somewhere else for a trial: a
    /// scheduled run would use the real ones.
    pub fn current() -> Result<Option<Self>> {
        if std::env::var_os("BALLAST_DATA_DIR").is_some_and(|d| !d.is_empty()) {
            return Ok(None);
        }
        let program = std::env::current_exe()?;
        let program =
            paths::from_native(&program).ok_or_else(|| Error::other("Ballast's own path isn't valid text."))?;
        Ok(Some(Self {
            system: System::CURRENT,
            folder: folder(),
            logs: paths::logs_dir(),
            program: stable(program),
            environment: kept("XDG_DATA_HOME").map(|v| ("XDG_DATA_HOME".to_owned(), v)).into_iter().collect(),
            user: platform::user_id(),
            suffix: "",
            tool: Box::new(run),
        }))
    }
}

fn kept(variable: &str) -> Option<String> {
    std::env::var(variable).ok().filter(|v| v.starts_with('/'))
}

fn folder() -> String {
    match System::CURRENT {
        System::Mac => join(paths::home(), "Library/LaunchAgents"),
        _ => join(&kept("XDG_CONFIG_HOME").unwrap_or_else(|| join(paths::home(), ".config")), "systemd/user"),
    }
}

fn run(line: &[&str]) -> Result<String, String> {
    let run = Run::new(line[0], line[1..].iter().copied()).environment(environment::diagnostics());
    let output = run.output().map_err(|e| e.to_string())?;
    if output.succeeded() { Ok(output.text()) } else { Err(output.tail()) }
}

/// Where an app bundle keeps its program.
const IN_APP: &str = ".app/Contents/MacOS/";

/// A package manager's folder has the version in it and goes with the next
/// update; the link on the PATH stays. The Mac app's own program is the
/// other way around: the app schedules itself by its real path, so its
/// command does too, whatever link it was started by.
fn stable(program: String) -> String {
    let real = paths::canonical(&program);
    if System::CURRENT == System::Mac && real.contains(IN_APP) {
        return real;
    }
    let same = |link: &String| paths::canonical(link) == paths::canonical(&program);
    environment::find("ballast").filter(same).unwrap_or(program)
}

/// Makes what's scheduled match what the person chose. Errors say what
/// couldn't be scheduled; the choice itself is saved either way.
pub fn sync(settings: &Settings, preferences: &Preferences, tasks: &[Task]) -> Result<()> {
    let Some(scheduler) = Scheduler::current()? else { return Ok(()) };
    for task in tasks {
        let wanted = match task {
            Task::AutoClean => settings.background && settings.any_enabled(),
            Task::SpaceCheck => preferences.low_space_alert,
        };
        if wanted {
            scheduler.install(*task)?;
        } else {
            scheduler.uninstall(*task)?;
        }
    }
    Ok(())
}

pub fn is_installed(task: Task) -> bool {
    Scheduler::current().is_ok_and(|s| s.is_some_and(|s| s.is_installed(task)))
}

fn write(path: &str, text: &[u8]) -> Result<bool> {
    let old = std::fs::read(paths::native(path)).ok();
    storage::write_if_changed(path, text)?;
    Ok(old.as_deref() != Some(text))
}

fn remove(path: &str) -> Result<()> {
    match std::fs::remove_file(paths::native(path)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

impl Scheduler<'_> {
    fn tell(&self, line: &[&str]) -> Result<String> {
        (self.tool)(line).map_err(|e| Error::other(format!("{} said: {e}", line[0])))
    }

    /// The name launchd knows it by.
    fn label(&self, task: Task) -> String {
        format!("dev.mamad.Ballast.{}{}", task.short_name(), self.suffix)
    }
    fn unit(&self, task: Task, kind: &str) -> String {
        format!("ballast-{}{}.{kind}", task.short_name(), self.suffix)
    }
    fn task_name(&self, task: Task) -> String {
        format!("Ballast {}{}", task.short_name(), self.suffix)
    }

    fn plist(&self, task: Task) -> String {
        join(&self.folder, &format!("{}.plist", self.label(task)))
    }

    pub fn is_installed(&self, task: Task) -> bool {
        match self.system {
            System::Mac => paths::exists(&self.plist(task)),
            System::Linux => paths::exists(&join(&self.folder, &self.unit(task, "timer"))),
            System::Windows => (self.tool)(&["schtasks", "/Query", "/TN", &self.task_name(task)]).is_ok(),
        }
    }

    /// Schedules it, or brings it up to date. Nothing is written or started
    /// again when it's already right.
    pub fn install(&self, task: Task) -> Result<()> {
        if self.program.chars().any(char::is_control) {
            return Err(Error::other("Ballast's own path has characters a scheduler can't take. Move it first."));
        }
        match self.system {
            System::Mac => self.install_agent(task),
            System::Linux => self.install_timer(task),
            System::Windows => self.install_task(task),
        }
    }

    pub fn uninstall(&self, task: Task) -> Result<()> {
        if !self.is_installed(task) {
            return Ok(());
        }
        match self.system {
            System::Mac => {
                // Fails when it isn't loaded, which is what's wanted.
                let _ = self.tell(&["/bin/launchctl", "bootout", &self.service(task)]);
                remove(&self.plist(task))
            }
            System::Linux => {
                let stopped = self.systemctl(&["disable", "--now", &self.unit(task, "timer")]);
                for kind in ["timer", "service"] {
                    remove(&join(&self.folder, &self.unit(task, kind)))?;
                }
                stopped.and_then(|()| self.systemctl(&["daemon-reload"]))
            }
            System::Windows => self.tell(&["schtasks", "/Delete", "/F", "/TN", &self.task_name(task)]).map(drop),
        }
    }

    // MARK: macOS

    fn service(&self, task: Task) -> String {
        format!("gui/{}/{}", self.user, self.label(task))
    }

    fn agent(&self, task: Task) -> Result<Vec<u8>> {
        use plist::Value;
        let mut agent = plist::Dictionary::new();
        let log = Value::from(join(&self.logs, &format!("{}.log", task.short_name())));
        agent.insert("Label".into(), self.label(task).into());
        agent.insert("LowPriorityIO".into(), true.into());
        agent.insert("Nice".into(), 10.into());
        agent.insert("ProcessType".into(), "Background".into());
        let line = vec![Value::from(self.program.as_str()), task.argument().into()];
        agent.insert("ProgramArguments".into(), Value::Array(line));
        agent.insert("StandardErrorPath".into(), log.clone());
        agent.insert("StandardOutPath".into(), log);
        match task {
            Task::AutoClean => {
                let mut time = plist::Dictionary::new();
                time.insert("Hour".into(), 12.into());
                time.insert("Minute".into(), 30.into());
                agent.insert("StartCalendarInterval".into(), Value::Dictionary(time));
            }
            Task::SpaceCheck => {
                agent.insert("StartInterval".into(), 3600.into());
            }
        }
        let mut text = Vec::new();
        Value::Dictionary(agent).to_writer_xml(&mut text).map_err(|e| Error::other(e.to_string()))?;
        Ok(text)
    }

    /// The app's agent does the same work with the app's own permissions, so
    /// it stays for as long as the app is there.
    fn is_the_apps(&self, plist: &str) -> bool {
        let agent = plist::Value::from_file(paths::native(plist)).ok();
        let program = agent.as_ref().and_then(|a| {
            a.as_dictionary()?.get("ProgramArguments")?.as_array()?.first()?.as_string().map(str::to_owned)
        });
        program.is_some_and(|p| p != self.program && p.contains(IN_APP) && paths::exists(&p))
    }

    fn install_agent(&self, task: Task) -> Result<()> {
        let path = self.plist(task);
        if self.is_the_apps(&path) {
            return Ok(());
        }
        std::fs::create_dir_all(paths::native(&self.logs))?;
        let was_loaded = paths::exists(&path);
        let agent = self.agent(task)?;
        // The app may have written the same in another order.
        let old = plist::Value::from_file(paths::native(&path)).ok();
        if old.is_some() && old == plist::Value::from_reader(std::io::Cursor::new(&agent)).ok() {
            return Ok(());
        }
        storage::write_atomic(&path, &agent)?;
        if was_loaded {
            let _ = self.tell(&["/bin/launchctl", "bootout", &self.service(task)]);
        }
        let domain = format!("gui/{}", self.user);
        let start = || self.tell(&["/bin/launchctl", "bootstrap", &domain, &path]);
        let result = start().or_else(|error| {
            if !was_loaded {
                return Err(error);
            }
            // launchd may still be letting go of the old one.
            std::thread::sleep(std::time::Duration::from_secs(1));
            start()
        });
        // Without its file nothing would start at the next login either.
        result.map(drop).inspect_err(|_| {
            let _ = remove(&path);
        })
    }

    // MARK: Linux

    fn systemctl(&self, arguments: &[&str]) -> Result<()> {
        let line: Vec<&str> = ["systemctl", "--user"].into_iter().chain(arguments.iter().copied()).collect();
        self.tell(&line).map(drop).map_err(|e| {
            Error::other(format!("Scheduling needs systemd running for your account, which didn't work here. {e}"))
        })
    }

    fn units(&self, task: Task) -> [(String, String); 2] {
        let environment: String =
            self.environment.iter().map(|(k, v)| format!("Environment={}\n", quoted(&format!("{k}={v}")))).collect();
        let service = format!(
            "[Unit]\nDescription={}\n\n[Service]\nType=oneshot\n{environment}ExecStart={} {}\n\
             Nice=19\nCPUSchedulingPolicy=idle\nIOSchedulingClass=idle\n",
            task.about(),
            quoted(&self.program),
            task.argument(),
        );
        let times = match task {
            // Persistent: a computer that was off at noon catches up.
            Task::AutoClean => "OnCalendar=*-*-* 12:30:00\nPersistent=true\n",
            // Loose, so it shares a wake-up with whatever else is due.
            Task::SpaceCheck => "OnCalendar=hourly\nAccuracySec=15min\n",
        };
        let timer =
            format!("[Unit]\nDescription={}\n\n[Timer]\n{times}\n[Install]\nWantedBy=timers.target\n", task.about());
        [(self.unit(task, "service"), service), (self.unit(task, "timer"), timer)]
    }

    fn install_timer(&self, task: Task) -> Result<()> {
        let mut changed = false;
        for (name, text) in self.units(task) {
            changed |= write(&join(&self.folder, &name), text.as_bytes())?;
        }
        let timer = self.unit(task, "timer");
        if !changed && self.systemctl(&["is-active", "--quiet", &timer]).is_ok() {
            return Ok(());
        }
        let started = self.systemctl(&["daemon-reload"]).and_then(|()| self.systemctl(&["enable", "--now", &timer]));
        started.inspect_err(|_| {
            for kind in ["timer", "service"] {
                let _ = remove(&join(&self.folder, &self.unit(task, kind)));
            }
        })
    }

    // MARK: Windows

    fn task_xml(&self, task: Task) -> String {
        let start = "<StartBoundary>2026-01-01T12:30:00</StartBoundary>";
        let trigger = match task {
            Task::AutoClean => format!(
                "<CalendarTrigger>{start}<ScheduleByDay><DaysInterval>1</DaysInterval></ScheduleByDay></CalendarTrigger>"
            ),
            Task::SpaceCheck => {
                format!("<TimeTrigger><Repetition><Interval>PT1H</Interval></Repetition>{start}</TimeTrigger>")
            }
        };
        let (limit, needs_power) = if task == Task::AutoClean { ("PT4H", true) } else { ("PT5M", false) };
        // conhost without a window: a console program would open one, every
        // hour, over whatever someone is doing.
        let arguments = format!("--headless \"{}\" {}", self.program.replace('/', "\\"), task.argument());
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n\
             <Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\
             <RegistrationInfo><Description>{}</Description></RegistrationInfo>\
             <Triggers>{trigger}</Triggers>\
             <Principals><Principal id=\"Author\"><LogonType>InteractiveToken</LogonType>\
             <RunLevel>LeastPrivilege</RunLevel></Principal></Principals>\
             <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\
             <DisallowStartIfOnBatteries>{needs_power}</DisallowStartIfOnBatteries>\
             <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\
             <StartWhenAvailable>true</StartWhenAvailable>\
             <ExecutionTimeLimit>{limit}</ExecutionTimeLimit><Priority>7</Priority></Settings>\
             <Actions Context=\"Author\"><Exec><Command>%SystemRoot%\\System32\\conhost.exe</Command>\
             <Arguments>{}</Arguments></Exec></Actions></Task>",
            escaped(task.about()),
            escaped(&arguments),
        )
    }

    fn install_task(&self, task: Task) -> Result<()> {
        // Task Scheduler takes the file once and keeps its own copy.
        let file = join(&self.logs, &format!("{}.xml", task.short_name()));
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(self.task_xml(task).encode_utf16().flat_map(u16::to_le_bytes));
        storage::write_atomic(&file, &bytes)?;
        let native = file.replace('/', "\\");
        let made = self.tell(&["schtasks", "/Create", "/F", "/TN", &self.task_name(task), "/XML", &native]);
        remove(&file)?;
        made.map(drop)
    }
}

/// One word of a systemd line.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%"))
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

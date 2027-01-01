//! Each system's jobs, in a folder of their own. The scheduler is never the
//! real one.

use std::cell::RefCell;

use super::*;

struct Fake {
    dir: tempfile::TempDir,
    told: RefCell<Vec<String>>,
}

impl Fake {
    fn new() -> Self {
        Self { dir: tempfile::tempdir().unwrap(), told: RefCell::default() }
    }

    fn at(&self, name: &str) -> String {
        join(&paths::from_native(self.dir.path()).unwrap(), name)
    }

    /// `refuse` is a word in the lines the scheduler fails.
    fn scheduler<'a>(&'a self, system: System, program: &str, refuse: &'static str) -> Scheduler<'a> {
        Scheduler {
            system,
            folder: self.at("agents"),
            logs: self.at("logs"),
            program: program.into(),
            environment: vec![("XDG_DATA_HOME".into(), "/data/50% \"x\"".into())],
            user: 501,
            suffix: "",
            tool: Box::new(move |line| {
                let line = line.join(" ");
                self.told.borrow_mut().push(line.clone());
                if refuse.is_empty() || !line.contains(refuse) { Ok(String::new()) } else { Err("refused".into()) }
            }),
        }
    }

    fn told(&self) -> Vec<String> {
        self.told.take()
    }

    fn agent(&self, task: Task) -> plist::Dictionary {
        let path = self.at(&format!("agents/dev.mamad.Ballast.{}.plist", task.short_name()));
        plist::Value::from_file(path).unwrap().into_dictionary().unwrap()
    }
}

#[test]
fn a_launch_agent_is_the_apps_with_this_program() {
    let fake = Fake::new();
    let scheduler = fake.scheduler(System::Mac, "/usr/local/bin/ballast", "");
    assert!(!scheduler.is_installed(Task::AutoClean));
    scheduler.uninstall(Task::AutoClean).unwrap();
    assert!(fake.told().is_empty(), "nothing to do is nothing done");

    scheduler.install(Task::AutoClean).unwrap();
    let plist = fake.at("agents/dev.mamad.Ballast.autoclean.plist");
    assert_eq!(fake.told(), [format!("/bin/launchctl bootstrap gui/501 {plist}")]);
    let agent = fake.agent(Task::AutoClean);
    let line: Vec<_> = agent["ProgramArguments"].as_array().unwrap().iter().filter_map(|v| v.as_string()).collect();
    assert_eq!(line, ["/usr/local/bin/ballast", "--auto-clean"]);
    let time = agent["StartCalendarInterval"].as_dictionary().unwrap();
    assert_eq!((time["Hour"].as_signed_integer(), time["Minute"].as_signed_integer()), (Some(12), Some(30)));
    assert_eq!(agent["StandardOutPath"].as_string().unwrap(), fake.at("logs/autoclean.log"));
    assert_eq!(
        (agent["ProcessType"].as_string(), agent["LowPriorityIO"].as_boolean()),
        (Some("Background"), Some(true))
    );

    scheduler.install(Task::AutoClean).unwrap();
    assert!(fake.told().is_empty(), "already right");
    // The app writes the same agent its own way.
    let file = fake.at("agents/dev.mamad.Ballast.autoclean.plist");
    let mut other = plist::Dictionary::new();
    for (key, value) in fake.agent(Task::AutoClean).into_iter().collect::<Vec<_>>().into_iter().rev() {
        other.insert(key, value);
    }
    plist::Value::Dictionary(other).to_file_binary(&file).unwrap();
    scheduler.install(Task::AutoClean).unwrap();
    assert!(fake.told().is_empty(), "the same in another order");
    fake.scheduler(System::Mac, "/new/ballast", "").install(Task::AutoClean).unwrap();
    assert!(fake.told()[0].ends_with("bootout gui/501/dev.mamad.Ballast.autoclean"));
    scheduler.uninstall(Task::AutoClean).unwrap();
    assert!(!scheduler.is_installed(Task::AutoClean));

    scheduler.install(Task::SpaceCheck).unwrap();
    assert_eq!(fake.agent(Task::SpaceCheck)["StartInterval"].as_signed_integer(), Some(3600));
}

#[test]
fn the_apps_own_agent_stays_while_the_app_does() {
    let fake = Fake::new();
    let app = fake.at("Ballast.app/Contents/MacOS/Ballast");
    std::fs::create_dir_all(paths::parent(&app).unwrap()).unwrap();
    std::fs::write(&app, "").unwrap();
    fake.scheduler(System::Mac, &app, "").install(Task::SpaceCheck).unwrap();
    let program = || fake.agent(Task::SpaceCheck)["ProgramArguments"].as_array().unwrap()[0].clone();
    fake.told();

    let mine = fake.scheduler(System::Mac, "/usr/local/bin/ballast", "");
    mine.install(Task::SpaceCheck).unwrap();
    assert!(fake.told().is_empty());
    assert_eq!(program().as_string(), Some(app.as_str()));
    // The app was thrown away: its agent would start nothing.
    std::fs::remove_file(&app).unwrap();
    mine.install(Task::SpaceCheck).unwrap();
    assert_eq!(program().as_string(), Some("/usr/local/bin/ballast"));
}

/// The app's command is a link to the program inside it, and its agents have
/// to be the app's own.
#[cfg(target_os = "macos")]
#[test]
fn the_apps_command_schedules_the_app() {
    let fake = Fake::new();
    let app = fake.at("Ballast.app/Contents/MacOS/Ballast");
    std::fs::create_dir_all(paths::parent(&app).unwrap()).unwrap();
    std::fs::write(&app, "").unwrap();
    std::os::unix::fs::symlink(&app, fake.at("ballast")).unwrap();
    assert_eq!(stable(fake.at("ballast")), paths::canonical(&app));
}

#[test]
fn a_systemd_timer_starts_an_idle_service() {
    let fake = Fake::new();
    let scheduler = fake.scheduler(System::Linux, "/opt/my \"50%\"/ballast", "is-active");
    scheduler.install(Task::AutoClean).unwrap();
    assert_eq!(
        fake.told(),
        ["systemctl --user daemon-reload", "systemctl --user enable --now ballast-autoclean.timer"]
    );
    let read = |name: &str| std::fs::read_to_string(fake.at(&format!("agents/{name}"))).unwrap();
    let service = read("ballast-autoclean.service");
    for line in [
        r#"ExecStart="/opt/my \"50%%\"/ballast" --auto-clean"#,
        r#"Environment="XDG_DATA_HOME=/data/50%% \"x\"""#,
        "IOSchedulingClass=idle",
        "Type=oneshot",
    ] {
        assert!(service.lines().any(|l| l == line), "{line}\n{service}");
    }
    assert!(read("ballast-autoclean.timer").contains("OnCalendar=*-*-* 12:30:00\nPersistent=true"));
    scheduler.install(Task::SpaceCheck).unwrap();
    assert!(read("ballast-spacecheck.timer").contains("OnCalendar=hourly"));
    fake.told();
    fake.scheduler(System::Linux, "/opt/my \"50%\"/ballast", "").install(Task::AutoClean).unwrap();
    assert_eq!(fake.told(), ["systemctl --user is-active --quiet ballast-autoclean.timer"]);

    scheduler.uninstall(Task::AutoClean).unwrap();
    assert!(!scheduler.is_installed(Task::AutoClean) && scheduler.is_installed(Task::SpaceCheck));
}

#[test]
fn a_scheduler_that_refuses_leaves_nothing_behind() {
    for (system, refuse) in [(System::Mac, "bootstrap"), (System::Linux, "enable"), (System::Windows, "Create")] {
        let fake = Fake::new();
        let scheduler = fake.scheduler(system, "/bin/ballast", refuse);
        assert!(scheduler.install(Task::AutoClean).unwrap_err().to_string().contains("refused"), "{system:?}");
        assert!(paths::names_in(&fake.at("agents")).is_empty(), "{system:?}");
        assert!(paths::names_in(&fake.at("logs")).is_empty(), "{system:?}");
        assert!(fake.scheduler(system, "/a\nb", "").install(Task::AutoClean).is_err());
    }
}

#[test]
fn a_windows_task_opens_no_window() {
    let fake = Fake::new();
    let scheduler = fake.scheduler(System::Windows, "C:/Tools & <x>/ballast.exe", "");
    let daily = scheduler.task_xml(Task::AutoClean);
    assert!(daily.contains(
        r"conhost.exe</Command><Arguments>--headless &quot;C:\Tools &amp; &lt;x&gt;\ballast.exe&quot; --auto-clean</Arguments>"
    ));
    assert!(daily.contains("<DaysInterval>1</DaysInterval>") && daily.contains("LeastPrivilege"));
    assert!(scheduler.task_xml(Task::SpaceCheck).contains("<Interval>PT1H</Interval>"));
    scheduler.install(Task::SpaceCheck).unwrap();
    let told = fake.told();
    assert!(told[0].starts_with("schtasks /Create /F /TN Ballast spacecheck /XML "), "{told:?}");
}

/// The real scheduler and the real program, on a machine that's thrown away
/// afterwards. `BALLAST_TEST_REAL_SCHEDULER` is the program's path, and only
/// the workflow sets it.
fn only_on_ci() -> Option<String> {
    let program = std::env::var("BALLAST_TEST_REAL_SCHEDULER").ok()?;
    let is_ci = std::env::var("GITHUB_ACTIONS").is_ok_and(|v| v == "true");
    is_ci.then(|| paths::normalize_separators(&program).into_owned())
}

/// Takes the job away however the test ends.
struct Installed(Scheduler<'static>);

impl Drop for Installed {
    fn drop(&mut self) {
        if let Err(error) = self.0.uninstall(Task::SpaceCheck) {
            eprintln!("left behind: {error}");
        }
    }
}

/// Starts Ballast with its files in `folder`, and writes down how it went.
fn wrapper(folder: &str, program: &str) -> String {
    let at = |name: &str| join(folder, name);
    if cfg!(windows) {
        let native = |path: &str| path.replace('/', "\\");
        let window = "Add-Type -Name W -Namespace B -MemberDefinition \
            '[DllImport(\"\"kernel32\"\")] public static extern System.IntPtr GetConsoleWindow(); \
            [DllImport(\"\"user32\"\")] public static extern bool IsWindowVisible(System.IntPtr w);'; \
            [B.W]::IsWindowVisible([B.W]::GetConsoleWindow())";
        let window = window.replace("\"\"", "\\\"");
        let text = format!(
            "@echo off\r\nset \"BALLAST_DATA_DIR={}\"\r\n\"{}\" %* >\"{}\" 2>&1\r\nset code=%errorlevel%\r\n\
             powershell -NoProfile -Command \"{window}\" >\"{}\" 2>&1\r\n>\"{}\" echo %code%\r\n",
            native(folder),
            native(program),
            native(&at("said")),
            native(&at("window")),
            native(&at("code")),
        );
        std::fs::write(paths::native(&at("run.cmd")), text).unwrap();
        return at("run.cmd");
    }
    let text = format!(
        "#!/bin/sh\nBALLAST_DATA_DIR='{folder}' '{program}' \"$@\" >'{folder}/said' 2>&1\necho $? >'{folder}/code'\n"
    );
    std::fs::write(at("run"), text).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(at("run"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    at("run")
}

#[test]
#[ignore = "schedules a real job: only for CI's temporary machines"]
fn the_real_scheduler_takes_it_runs_it_and_lets_it_go() {
    let Some(program) = only_on_ci() else { return eprintln!("not on CI, so nothing was scheduled") };
    if System::CURRENT == System::Linux && run(&["systemctl", "--user", "show-environment"]).is_err() {
        return eprintln!("NOT TESTED: this machine runs no systemd for its user");
    }
    let dir = tempfile::tempdir().unwrap();
    let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
    let at = |name: &str| join(&root, name);
    // Never a notification, whatever the disk looks like.
    std::fs::write(paths::native(&at("settings.json")), r#"{"lowSpaceAlert": false}"#).unwrap();
    let task = Task::SpaceCheck;
    let job = Installed(Scheduler {
        system: System::CURRENT,
        folder: folder(),
        logs: at("logs"),
        program: wrapper(&root, &program),
        environment: Vec::new(),
        user: platform::user_id(),
        suffix: "-ci-test",
        tool: Box::new(run),
    });
    assert!(!job.0.is_installed(task));
    job.0.install(task).unwrap();
    assert!(job.0.is_installed(task));
    job.0.install(task).unwrap();

    let (service, unit, name) = (job.0.service(task), job.0.unit(task, "service"), job.0.task_name(task));
    let (listed, start): (Vec<&str>, Vec<&str>) = match System::CURRENT {
        System::Mac => (vec!["/bin/launchctl", "print", &service], vec!["/bin/launchctl", "kickstart", &service]),
        System::Linux => {
            (vec!["systemctl", "--user", "list-timers", "--all"], vec!["systemctl", "--user", "start", &unit])
        }
        System::Windows => {
            (vec!["schtasks", "/Query", "/V", "/FO", "LIST", "/TN", &name], vec!["schtasks", "/Run", "/TN", &name])
        }
    };
    let listing = run(&listed).unwrap();
    assert!(listing.contains("-ci-test"), "{listing}");
    run(&start).unwrap();
    let read = |name: &str| std::fs::read_to_string(paths::native(&at(name))).unwrap_or_default();
    for _ in 0..600 {
        if !read("code").trim().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    eprintln!("said {:?}, code {:?}, window {:?}", read("said"), read("code"), read("window"));
    assert_eq!(read("code").trim(), "0", "{}", run(&listed).unwrap_or_default());
    assert_eq!(read("said"), "", "quiet when nothing happened");
    assert!(read("status.json").contains("freeBytes"), "it looked at free space");
    if cfg!(windows) {
        assert_eq!(read("window").trim(), "False", "no window over what someone is doing");
    }

    job.0.uninstall(task).unwrap();
    assert!(!job.0.is_installed(task));
    let after = run(&listed).unwrap_or_default();
    assert!(!after.contains("-ci-test"), "{after}");
}

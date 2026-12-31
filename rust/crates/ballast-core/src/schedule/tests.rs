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
        let path = self.at(&format!("agents/{}.plist", task.label()));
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

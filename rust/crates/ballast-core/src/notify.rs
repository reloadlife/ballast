//! A notification from a run nobody is watching.

use std::time::Duration;

use crate::command::{CommandError, Run, environment};
use crate::system::System;
use crate::{Error, Result};

/// Shows one, through what the system comes with. Fails when nothing took it.
pub fn post(title: &str, body: &str) -> Result<()> {
    let mut last = None;
    for run in ways(System::CURRENT, title, body) {
        match run.output() {
            Ok(output) if output.succeeded() => return Ok(()),
            Ok(output) => last = Some(output.tail()),
            // Not installed: the next way may be.
            Err(CommandError::Launch { detail, .. }) => last = last.or(Some(detail)),
            Err(error) => last = Some(error.to_string()),
        }
    }
    Err(Error::other(format!("The notification couldn't be shown: {}", last.unwrap_or_default())))
}

/// PowerShell can only post as an app Windows knows, itself for one.
const TOAST: &str = "$ErrorActionPreference = 'Stop'; \
    [void][Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]; \
    $xml = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
    $text = $xml.GetElementsByTagName('text'); \
    [void]$text.Item(0).AppendChild($xml.CreateTextNode($env:BALLAST_TITLE)); \
    [void]$text.Item(1).AppendChild($xml.CreateTextNode($env:BALLAST_BODY)); \
    $app = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe'; \
    $toast = New-Object Windows.UI.Notifications.ToastNotification $xml; \
    [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($app).Show($toast)";

/// The text is always an argument or a variable, never part of a script.
fn ways(system: System, title: &str, body: &str) -> Vec<Run> {
    let mut variables = environment::diagnostics();
    let run = |program: &str, arguments: &[&str]| Run::new(program, arguments.iter().copied());
    let runs = match system {
        System::Mac => vec![run(
            "/usr/bin/osascript",
            &[
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                title,
                body,
            ],
        )],
        System::Linux => vec![
            run("notify-send", &["--app-name=Ballast", "--icon=drive-harddisk", "--", title, body]),
            // Comes with systemd, so it's there whenever a timer started us.
            run(
                "busctl",
                &[
                    "--user",
                    "call",
                    "org.freedesktop.Notifications",
                    "/org/freedesktop/Notifications",
                    "org.freedesktop.Notifications",
                    "Notify",
                    "susssasa{sv}i",
                    "Ballast",
                    "0",
                    "drive-harddisk",
                    title,
                    body,
                    "0",
                    "0",
                    "10000",
                ],
            ),
        ],
        System::Windows => {
            variables.insert("BALLAST_TITLE".into(), title.into());
            variables.insert("BALLAST_BODY".into(), body.into());
            // The first one after a start wakes Windows' notification service,
            // which took over 30 seconds on a busy machine.
            let show = run("powershell", &["-NoProfile", "-NonInteractive", "-Command", TOAST]);
            vec![show.timeout(Duration::from_secs(120))]
        }
    };
    runs.into_iter().map(|r| r.environment(variables.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_never_becomes_part_of_a_script() {
        for system in [System::Mac, System::Linux, System::Windows] {
            let runs = ways(system, "$(title)", "\"; do shell script \"x");
            assert!(!runs.is_empty());
            for run in runs {
                let text = format!("{run:?}");
                assert_eq!(text.matches("$(title)").count(), 1, "{text}");
                assert!(!text.contains("$(title) "), "an argument of its own: {text}");
            }
        }
    }

    /// Only on CI's temporary machines: it would appear on someone's screen.
    #[test]
    #[ignore = "shows a real notification"]
    fn the_system_takes_a_real_one() {
        if std::env::var_os("BALLAST_TEST_REAL_SCHEDULER").is_none() {
            return eprintln!("not on CI, so nothing was shown");
        }
        if System::CURRENT == System::Linux {
            return eprintln!("NOT TESTED: a server has nothing that shows notifications");
        }
        post("Ballast", "A test: 12 GB & \"more\" <left>").unwrap();
    }
}

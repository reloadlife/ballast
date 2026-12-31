use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use ballast_core::monitor::hold_lock::{self, HoldLock, PLACE};
use ballast_core::monitor::thermal::{Fan, FanControl, Held, Preset, Speed, choose};
use ballast_core::{Error, Result, format, monitor};
use serde::Serialize;

use super::person;
use crate::interrupt::Interrupt;
use crate::output::Output;

#[derive(clap::Args)]
pub struct Options {
    /// Hold a speed until Control-C: quiet, balanced, cool, full, or RPM
    #[arg(long, value_name = "SPEED", value_parser = speed)]
    hold: Option<Speed>,
    /// Only this fan, by its number in the list
    #[arg(long, value_name = "N", requires = "hold", value_parser = clap::value_parser!(u8).range(1..))]
    fan: Option<u8>,
    /// Let all fans follow the temperature again
    #[arg(long, conflicts_with = "hold")]
    auto: bool,
    /// Do that once the process that started this one is gone
    #[arg(long, hide = true, requires = "auto")]
    guard: bool,
}

fn speed(text: &str) -> std::result::Result<Speed, String> {
    Ok(match text {
        "quiet" => Speed::Preset(Preset::Quiet),
        "balanced" => Speed::Preset(Preset::Balanced),
        "cool" => Speed::Preset(Preset::Cool),
        "full" => Speed::Preset(Preset::FullBlast),
        _ => match text.parse() {
            Ok(rpm @ 1..=20_000) => Speed::Rpm(rpm),
            _ => return Err("quiet, balanced, cool, full, or a number of revolutions per minute".into()),
        },
    })
}

#[derive(Serialize)]
struct Answer {
    fans: Vec<Fan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'static str>,
}

pub fn run(options: &Options, output: &Output) -> Result<()> {
    if options.guard {
        return guard();
    }
    if let Some(speed) = options.hold {
        return hold(options.fan.map(|n| usize::from(n) - 1), speed);
    }
    if options.auto {
        automatic()?;
    }
    // No connection means no fans, and the note says why.
    let fans = monitor::fan_control().map_or_else(|_| Vec::new(), |mut c| c.read().fans);
    let note = if fans.is_empty() { monitor::missing_sensors() } else { None };
    output.show(&Answer { fans, note }, |a| {
        for fan in &a.fans {
            println!("{}", line(fan));
        }
        if a.fans.is_empty() {
            println!("No fans found. {}", a.note.unwrap_or("Some computers have none."));
        }
    })
}

/// Every fan back to what it was, or to what the driver calls automatic. A
/// hold that runs notices and ends.
fn automatic() -> Result<()> {
    let mut control = monitor::fan_control()?;
    if !control.read().fans.iter().any(|f| f.manual && f.can_set) {
        return Ok(());
    }
    if !is_administrator() {
        return Err(not_administrator());
    }
    // While a hold runs, the notes stay its own.
    let lock = HoldLock::acquire(PLACE).ok();
    for note in hold_lock::notes(PLACE) {
        control.recall(&note);
    }
    control.release(None)?;
    lock.map_or(Ok(()), |mut lock| lock.save(&[]))
}

fn not_administrator() -> Error {
    Error::other("Administrator privileges are required to change fan speed. Run it with sudo.")
}

pub fn line(fan: &Fan) -> String {
    let range = if fan.max_rpm > 1 {
        format!(", {} to {}", format::count(fan.min_rpm), format::count(fan.max_rpm))
    } else {
        String::new()
    };
    let duty = fan.duty.map_or(String::new(), |d| format!(", driven at {d}%"));
    let mode = if fan.manual { "held" } else { "automatic" };
    format!("{:>6} RPM  {}. {} ({mode}{range}{duty})", format::count(fan.rpm), fan.index + 1, fan.name)
}

/// Holds the speed for as long as this runs. Once it ends, however it does,
/// the fans are automatic: when asked to, on an error, when the processor
/// gets hot, and through `Guard` even when this process is killed.
fn hold(fan: Option<usize>, speed: Speed) -> Result<()> {
    person::required()?;
    let mut control = monitor::fan_control()?;
    if let (true, Some(why)) = (control.read().fans.is_empty(), monitor::missing_sensors()) {
        return Err(Error::other(why));
    }
    if !is_administrator() {
        return Err(not_administrator());
    }
    let mut lock = HoldLock::acquire(PLACE)?;
    // Looked at anew: until now, another hold may have been running.
    let mut control = monitor::fan_control()?;
    // Left by a hold that crashed.
    let left: Vec<usize> = hold_lock::notes(PLACE).iter().filter_map(|note| control.recall(note)).collect();
    let chosen = choose(&control.read(), fan, speed)?;
    let question = "Hold the speed until you press Control-C? Too little air makes the computer hot, so this ends by itself when a part gets too hot.";
    if !person::agrees(question)? {
        println!("Nothing was changed.");
        return Ok(());
    }
    let interrupt = Interrupt::catch();
    #[cfg(unix)]
    // SAFETY: Control-Z would leave the fans held with nobody watching.
    unsafe {
        libc::signal(libc::SIGTSTP, libc::SIG_IGN);
    }
    control.release(Some(&left))?;
    // Before anything changes: how things were, and who puts that back.
    let notes: Vec<String> = chosen.iter().map(|i| control.note(*i)).collect();
    lock.save(&notes)?;
    let _guard = Guard::start(&lock)?;
    let kept = keep(control.as_mut(), fan, speed, &interrupt);
    // Usually done by now. Without notes, the guard has nothing left to do.
    control.release(Some(&chosen))?;
    lock.save(&[])?;
    kept
}

fn keep(control: &mut dyn FanControl, fan: Option<usize>, speed: Speed, interrupt: &Interrupt) -> Result<()> {
    let mut held = Held::new(control, fan, speed)?;
    println!("Holding. Press Control-C to go back to automatic.");
    let in_place = std::io::stdout().is_terminal();
    while !interrupt.wait(Duration::from_secs(2)) {
        let now = held.check()?;
        if in_place {
            let rpm: Vec<String> = now.fans.iter().map(|f| format!("{} RPM", format::count(f.rpm))).collect();
            print!("\rCPU {:.0} °C  {}\x1b[K", now.cpu().unwrap_or(0.0), rpm.join("  "));
            std::io::stdout().flush()?;
        }
    }
    held.release()?;
    println!("{}The fans follow the temperature again.", if in_place { "\r\x1b[K" } else { "" });
    Ok(())
}

fn is_administrator() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: takes nothing and can't fail.
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(unix))]
    true
}

/// A second process that gives the fans back when this one is gone, even if
/// it's killed: then the pipe between them closes. All it can do is make
/// fans automatic, so it needs nobody's permission.
struct Guard(Child);

impl Guard {
    fn start(lock: &HoldLock) -> Result<Self> {
        let mut command = Command::new(std::env::current_exe()?);
        command.args(["fans", "--auto", "--guard"]).stdin(Stdio::piped()).stdout(Stdio::piped());
        // As its error output the guard gets the lock, so no other hold can
        // begin before it's done. It never writes there.
        command.stderr(lock.share()?);
        #[cfg(unix)]
        // Away from the terminal's Control-C.
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let guard = Self(command.spawn()?);
        guard.ready()
    }

    fn ready(mut self) -> Result<Self> {
        let mut line = String::new();
        if let Some(output) = self.0.stdout.take() {
            BufReader::new(output).read_line(&mut line)?;
        }
        if line.trim() == READY {
            Ok(self)
        } else {
            Err(Error::other("Couldn't make sure that the fans are given back, so they weren't changed."))
        }
    }
}

const READY: &str = "ready";

impl Drop for Guard {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

fn guard() -> Result<()> {
    let Ok(mut control) = monitor::fan_control() else { return Ok(()) };
    // Closing the terminal must not end this one first.
    let _interrupt = Interrupt::catch();
    println!("{READY}");
    let _ = std::io::stdin().read_to_end(&mut Vec::new());
    let held: Vec<usize> = hold_lock::notes(PLACE).iter().filter_map(|note| control.recall(note)).collect();
    // An error has nowhere to go; `fans` shows what's still held, and the
    // notes stay for `fans --auto`.
    let _ = control.release(Some(&held));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test: the signal is the whole process's.
    #[cfg(unix)]
    #[test]
    fn a_signal_or_heat_gives_the_fans_back() {
        use ballast_core::monitor::sysfs::Hwmon;

        let dir = tempfile::tempdir().unwrap();
        let chip = dir.path().join("hwmon0");
        std::fs::create_dir(&chip).unwrap();
        let write = |name: &str, value: &str| std::fs::write(chip.join(name), value).unwrap();
        let mode = || std::fs::read_to_string(chip.join("pwm1_enable")).unwrap();
        for (name, value) in [
            ("name", "coretemp"),
            ("temp1_input", "60000"),
            ("fan1_input", "900"),
            ("pwm1", "80"),
            ("pwm1_enable", "5"),
        ] {
            write(name, value);
        }
        let interrupt = Interrupt::catch();
        let quiet = Speed::Preset(Preset::Quiet);
        let mut control = Hwmon::find(dir.path(), false);

        // It gets hot while the fan is held.
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                assert_eq!(mode(), "1");
                write("temp1_input", "95000");
            });
            assert!(keep(&mut control, None, quiet, &interrupt).is_err());
        });
        assert_eq!(mode(), "5");

        write("temp1_input", "60000");
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                assert_eq!(mode(), "1");
                // SAFETY: caught above.
                unsafe { libc::raise(libc::SIGTERM) };
            });
            keep(&mut control, None, quiet, &interrupt).unwrap();
        });
        assert_eq!(mode(), "5");
    }

    #[test]
    fn speeds_are_names_or_numbers() {
        assert_eq!(speed("quiet"), Ok(Speed::Preset(Preset::Quiet)));
        assert_eq!(speed("4500"), Ok(Speed::Rpm(4500)));
        assert!(["0", "-5", "fast", "", "999999"].iter().all(|t| speed(t).is_err()));
    }
}

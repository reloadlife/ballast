use serde_json::Value;

use super::*;
use crate::paths::{self, join};
use crate::volumes::{Mount, MountTable};

pub(super) const JOBS: &[Job] = &[
    (Section::Storage, drives),
    (Section::Security, |_| {
        vec![encryption(MountTable::read().of(&paths::canonical(paths::home())), "/sys/class/block")]
    }),
    (Section::Security, |cancel| {
        let read = |file: &str| std::fs::read_to_string(file).ok();
        vec![firewall(read("/etc/ufw/ufw.conf").as_deref(), &units(&["firewalld", "nftables"], "is-active", cancel))]
    }),
    (Section::Security, |cancel| vec![updates("/", cancel)]),
];

/// Which of these systemd units are active, or enabled.
fn units(names: &[&'static str], question: &str, cancel: &CancelFlag) -> Vec<&'static str> {
    // One line for each, and an exit status that only says "not all".
    let Ok(output) = run("systemctl", &[&[question], names].concat(), cancel) else { return Vec::new() };
    let text = output.text();
    let yes = text.lines().map(|l| matches!(l.trim(), "active" | "enabled"));
    names.iter().zip(yes).filter(|(_, yes)| *yes).map(|(name, _)| *name).collect()
}

// MARK: Drives

/// Physical drives by kernel name, with their models.
pub(super) fn physical(block: &str) -> Vec<(String, String)> {
    let mut drives: Vec<(String, String)> = paths::names_in(block)
        .into_iter()
        // Loops, RAM and mapped devices have no hardware behind them, a
        // virtual machine's disks (vda, xvda) none of their own, and a disc
        // drive or an empty card reader nothing to report.
        .filter(|name| {
            paths::exists(&join(block, &format!("{name}/device")))
                && !["sr", "vd", "xvd"].iter().any(|v| name.starts_with(v))
        })
        .filter(|name| {
            std::fs::read_to_string(join(block, &format!("{name}/size"))).is_ok_and(|size| size.trim() != "0")
        })
        .map(|name| {
            let model = std::fs::read_to_string(join(block, &format!("{name}/device/model"))).unwrap_or_default();
            let model = if model.trim().is_empty() { name.clone() } else { model.trim().to_owned() };
            (name, model)
        })
        .collect();
    drives.sort();
    drives
}

const UDISKS: &str = "org.freedesktop.UDisks2";
const NVME: &str = "org.freedesktop.UDisks2.NVMe.Controller";

/// UDisks reads SMART every few minutes and tells any account what it saw,
/// without waking a drive. `smartctl` is for systems without it, and mostly
/// needs an administrator.
fn drives(cancel: &CancelFlag) -> Vec<Check> {
    let drives = physical("/sys/block");
    if drives.is_empty() {
        let error = Error::other("No physical drives were reported.");
        return vec![Check::unavailable("drives", "Physical drives", &error)];
    }
    let busctl = |arguments: &[&str]| -> Option<Value> {
        let output =
            run("busctl", &[&["--system", "--json=short", "call", UDISKS], arguments].concat(), cancel).ok()?;
        serde_json::from_slice(&succeeded(output).ok()?.stdout).ok()
    };
    let known = busctl(&["/org/freedesktop/UDisks2", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects"]);
    let mut checks = Vec::new();
    for (id, model) in drives {
        let seen = known.as_ref().and_then(|k| udisks(k, &id));
        if let Some(seen) = seen {
            checks.push(smart(&id, &model, Some(seen.failing), "", "UDisks"));
            if seen.is_nvme {
                let more = busctl(&[&seen.drive, NVME, "SmartGetAttributes", "a{sv}", "0"]);
                checks.extend(more.map(|m| nvme_wear(&m).checks(&id, "UDisks")).unwrap_or_default());
            }
            continue;
        }
        // Never spins up a drive that sleeps.
        let device = format!("/dev/{id}");
        let output = run("smartctl", &["--json", "--nocheck=standby", "-H", "-A", &device], cancel);
        let answer = output.ok().and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok()).unwrap_or_default();
        let (failing, wear) = smartctl(&answer);
        let unknown = "SMART status can't be read for this drive. It takes UDisks, or smartctl with administrator rights, and a drive or enclosure that reports it.";
        checks.push(smart(&id, &model, failing, unknown, "smartctl"));
        checks.extend(wear.checks(&id, "smartctl"));
    }
    checks
}

#[derive(Debug, PartialEq)]
pub(super) struct Seen {
    pub failing: bool,
    pub drive: String,
    pub is_nvme: bool,
}

/// What UDisks last read from the drive behind a block device; None when it
/// never has. Values come wrapped: `{"type": "b", "data": false}`.
pub(super) fn udisks(answer: &Value, id: &str) -> Option<Seen> {
    let objects = &answer["data"][0];
    let block = &objects[format!("/org/freedesktop/UDisks2/block_devices/{id}")]["org.freedesktop.UDisks2.Block"];
    let drive = block["Drive"]["data"].as_str().filter(|d| d.starts_with('/'))?;
    let was_read = |part: &Value| part["SmartUpdated"]["data"].as_u64().is_some_and(|t| t > 0);
    let ata = &objects[drive]["org.freedesktop.UDisks2.Drive.Ata"];
    let nvme = &objects[drive][NVME];
    let (failing, is_nvme) = if was_read(ata) {
        (ata["SmartFailing"]["data"].as_bool()?, false)
    } else if was_read(nvme) {
        (!nvme["SmartCriticalWarning"]["data"].as_array()?.is_empty(), true)
    } else {
        return None;
    };
    Some(Seen { failing, drive: drive.to_owned(), is_nvme })
}

pub(super) fn nvme_wear(answer: &Value) -> Wear {
    let number = |key: &str| &answer["data"][0][key]["data"];
    Wear {
        percent_used: number("percent_used").as_i64(),
        spare: number("avail_spare").as_i64(),
        spare_threshold: number("spare_thresh").as_i64(),
        media_errors: number("media_errors").as_u64(),
    }
}

pub(super) fn smartctl(answer: &Value) -> (Option<bool>, Wear) {
    let log = &answer["nvme_smart_health_information_log"];
    let wear = Wear {
        percent_used: log["percentage_used"].as_i64(),
        spare: log["available_spare"].as_i64(),
        spare_threshold: log["available_spare_threshold"].as_i64(),
        media_errors: log["media_errors"].as_u64(),
    };
    (answer["smart_status"]["passed"].as_bool().map(|passed| !passed), wear)
}

// MARK: Security

/// Whether the disk under the home folder is encrypted, from what the
/// kernel says about the devices it's made of.
pub(super) fn encryption(home: Option<&Mount>, block: &str) -> Check {
    let check = |state, detail: &str| Check::new("encryption", "Disk encryption", state, detail, "/sys/class/block");
    let encrypted = home.and_then(|mount| {
        if mount.format == "ecryptfs" {
            return Some(true);
        }
        let device = std::fs::canonicalize(&mount.source).unwrap_or_else(|_| mount.source.clone().into());
        let device = device.to_str()?.strip_prefix("/dev/")?.to_owned();
        is_encrypted(&join(block, &device), 0)
    });
    match encrypted {
        Some(true) => check(State::Passed, "The disk holding your home folder is encrypted."),
        Some(false) => check(
            State::Attention,
            "The disk holding your home folder isn't encrypted, so whoever takes it can read your files. Most installers offer LUKS encryption.",
        ),
        None => check(State::Unavailable, "Ballast can't tell whether this kind of disk is encrypted."),
    }
}

/// None when the kernel doesn't know the device.
fn is_encrypted(device: &str, depth: usize) -> Option<bool> {
    if !paths::exists(device) || depth > 8 {
        return None;
    }
    let kind = std::fs::read_to_string(join(device, "dm/uuid")).unwrap_or_default();
    if kind.starts_with("CRYPT-") {
        return Some(true);
    }
    // LVM or RAID on top of encrypted parts: all of them have to be.
    let slaves = join(device, "slaves");
    let parts = paths::names_in(&slaves);
    let parts: Option<Vec<bool>> = parts.iter().map(|p| is_encrypted(&join(&slaves, p), depth + 1)).collect();
    parts.map(|p| !p.is_empty() && p.into_iter().all(|yes| yes))
}

pub(super) fn firewall(ufw: Option<&str>, active: &[&str]) -> Check {
    let check = |state, detail: &str, source: &str| Check::new("firewall", "Firewall", state, detail, source);
    let is_on = ufw.map(|text| {
        text.lines().filter_map(|l| l.trim().strip_prefix("ENABLED=")).next_back().is_some_and(|v| v.trim() == "yes")
    });
    if active.contains(&"firewalld") {
        check(State::Passed, "firewalld is running.", "systemctl")
    } else if is_on == Some(true) {
        check(State::Passed, "ufw is on.", "/etc/ufw/ufw.conf")
    } else if active.contains(&"nftables") {
        let detail = "nftables loaded its rules. What they block can't be read without administrator rights.";
        check(State::Information, detail, "systemctl")
    } else if is_on == Some(false) {
        check(State::Attention, "ufw is installed but off. `sudo ufw enable` turns it on.", "/etc/ufw/ufw.conf")
    } else {
        let detail = "None of ufw, firewalld and nftables is running. Rules set another way can't be read without administrator rights.";
        check(State::Information, detail, "systemctl")
    }
}

/// `root` is "/" outside tests.
pub(super) fn updates(root: &str, cancel: &CancelFlag) -> Check {
    let apt = join(root, "etc/apt/apt.conf.d");
    let (state, detail, source) = if paths::exists(&apt) {
        let (state, detail) = match unattended_upgrades(&apt) {
            Some(true) => (State::Passed, "Security updates are installed by themselves."),
            Some(false) => (
                State::Attention,
                "Updates aren't installed by themselves. `sudo dpkg-reconfigure unattended-upgrades` changes that.",
            ),
            None => (State::Information, "Updates aren't installed by themselves here, so install them often."),
        };
        (state, detail, "/etc/apt/apt.conf.d")
    } else if paths::exists(&join(root, "etc/dnf")) {
        let timers = ["dnf5-automatic.timer", "dnf-automatic.timer", "dnf-automatic-install.timer"];
        if units(&timers, "is-enabled", cancel).is_empty() {
            (State::Information, "Updates aren't installed by themselves here, so install them often.", "systemctl")
        } else {
            (State::Passed, "dnf looks for updates by itself.", "systemctl")
        }
    } else {
        (State::Unavailable, "Ballast can't tell how this system is kept up to date.", "Local check")
    };
    let waits = paths::exists(&join(root, "run/reboot-required"));
    let detail = if waits { format!("{detail} An installed update waits for a restart.") } else { detail.into() };
    Check::new("updates", "Automatic updates", state, detail, source)
}

/// apt reads these files in order, and the last word counts.
fn unattended_upgrades(folder: &str) -> Option<bool> {
    let mut names = paths::names_in(folder);
    names.sort();
    let texts = names.iter().filter_map(|n| std::fs::read_to_string(join(folder, n)).ok());
    texts
        .flat_map(|text| {
            let values = text.lines().filter_map(|line| {
                let value = line.trim().strip_prefix("APT::Periodic::Unattended-Upgrade")?;
                Some(value.trim().trim_end_matches(';').trim().trim_matches('"') != "0")
            });
            values.collect::<Vec<_>>()
        })
        .last()
}

use plist::Dictionary;

use super::*;

pub(super) const JOBS: &[Job] = &[
    (Section::Storage, drives),
    (Section::Security, |cancel| vec![security(&FILEVAULT, cancel)]),
    (Section::Security, |cancel| vec![security(&SIP, cancel)]),
    (Section::Security, |cancel| vec![security(&GATEKEEPER, cancel)]),
    (Section::Security, |cancel| vec![security(&FIREWALL, cancel)]),
];

const DISKUTIL: &str = "/usr/sbin/diskutil";

/// One security setting read from a command-line tool.
pub(super) struct Setting {
    pub path: &'static str,
    pub argument: &'static str,
    pub title: &'static str,
    pub enabled: &'static str,
    pub disabled: &'static str,
    pub advice: &'static str,
}

pub(super) const FILEVAULT: Setting = Setting {
    path: "/usr/bin/fdesetup",
    argument: "status",
    title: "FileVault",
    enabled: "FileVault is On.",
    disabled: "FileVault is Off.",
    advice: "Turn on disk encryption in Privacy & Security.",
};
pub(super) const SIP: Setting = Setting {
    path: "/usr/bin/csrutil",
    argument: "status",
    title: "System Integrity Protection",
    enabled: "System Integrity Protection status: enabled.",
    disabled: "System Integrity Protection status: disabled.",
    advice: "Review why SIP is disabled before changing it in Recovery.",
};
const GATEKEEPER: Setting = Setting {
    path: "/usr/sbin/spctl",
    argument: "--status",
    title: "Gatekeeper",
    enabled: "assessments enabled",
    disabled: "assessments disabled",
    advice: "Review app security in Privacy & Security.",
};
pub(super) const FIREWALL: Setting = Setting {
    path: "/usr/libexec/ApplicationFirewall/socketfilterfw",
    argument: "--getglobalstate",
    title: "Firewall",
    enabled: "Firewall is enabled. (State = 1)",
    disabled: "Firewall is disabled. (State = 0)",
    advice: "Review incoming connections in Network → Firewall.",
};

fn plist(bytes: &[u8]) -> Result<Dictionary> {
    let value = plist::Value::from_reader(std::io::Cursor::new(bytes)).ok();
    value
        .and_then(plist::Value::into_dictionary)
        .ok_or_else(|| Error::other("macOS returned an unrecognized diagnostic format."))
}

fn diskutil(arguments: &[&str], cancel: &CancelFlag) -> Result<Dictionary> {
    plist(&succeeded(run(DISKUTIL, arguments, cancel)?)?.stdout)
}

/// One after the other: each is a question to one drive.
fn drives(cancel: &CancelFlag) -> Vec<Check> {
    let disks = diskutil(&["list", "-plist", "physical"], cancel).and_then(|list| {
        let disks: Vec<String> = list
            .get("WholeDisks")
            .and_then(|d| d.as_array())
            .into_iter()
            .flatten()
            .filter_map(|d| d.as_string().map(str::to_owned))
            .filter(|d| d.strip_prefix("disk").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
            .collect();
        if disks.is_empty() { Err(Error::other("No physical drives were reported.")) } else { Ok(disks) }
    });
    match disks {
        Ok(disks) => disks
            .iter()
            .flat_map(|id| match diskutil(&["info", "-plist", id], cancel) {
                Ok(disk) => drive(&disk, id),
                Err(e) => vec![Check::unavailable(&format!("{id}-smart"), &format!("{id} · SMART"), &e)],
            })
            .collect(),
        Err(e) => vec![Check::unavailable("drives", "Physical drives", &e)],
    }
}

/// `diskutil info -plist`.
pub(super) fn drive(disk: &Dictionary, id: &str) -> Vec<Check> {
    let text = |key: &str| disk.get(key).and_then(|v| v.as_string()).filter(|t| !t.is_empty());
    let failing = match text("SMARTStatus") {
        Some("Verified") => Some(false),
        Some("Failing") => Some(true),
        _ => None,
    };
    let unknown = "SMART status is not available through macOS for this drive or enclosure.";
    let source = format!("diskutil info · {id}");
    let mut checks = vec![smart(id, text("MediaName").unwrap_or(id), failing, unknown, &source)];
    // Optional and different from drive to drive, as the key says.
    let metrics = disk.get("SMARTDeviceSpecificKeysMayVaryNotGuaranteed").and_then(|m| m.as_dictionary());
    if let Some(metrics) = metrics {
        let number = |key: &str| metrics.get(key).and_then(|v| v.as_signed_integer());
        // One 128-bit count in two halves; either half missing is unknown.
        let half = |key: &str| metrics.get(key).and_then(|v| v.as_unsigned_integer());
        let errors = half("MEDIA_ERRORS_0").zip(half("MEDIA_ERRORS_1"));
        let wear = Wear {
            percent_used: number("PERCENTAGE_USED"),
            spare: number("AVAILABLE_SPARE"),
            spare_threshold: number("AVAILABLE_SPARE_THRESHOLD"),
            media_errors: errors.map(|(low, high)| if high > 0 { u64::MAX } else { low }),
        };
        checks.extend(wear.checks(id, &source));
    }
    checks
}

fn security(setting: &Setting, cancel: &CancelFlag) -> Check {
    let read = run(setting.path, &[setting.argument], cancel).and_then(|output| {
        // Some exit with an error to say "off": the words count first.
        let check = read_security(setting, &output.text());
        if check.state == State::Unavailable { succeeded(output).map(|_| check) } else { Ok(check) }
    });
    read.unwrap_or_else(|e| Check::unavailable(setting.path, setting.title, &e))
}

/// Compares the tool's first line with the exact wording; more lines (a
/// custom SIP configuration's details) are ignored. The firewall and
/// FileVault, whose wording varies, are read by what they mean.
pub(super) fn read_security(setting: &Setting, output: &str) -> Check {
    let check = |state, detail: String| Check::new(setting.path, setting.title, state, detail, setting.path);
    if setting.path == FIREWALL.path {
        let state = output.split_once("State = ").map(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).next());
        match state.flatten() {
            Some("1") => return check(State::Passed, "Firewall is on.".into()),
            // Stricter than 1.
            Some("2") => {
                return check(State::Passed, "Firewall is on and blocks all incoming connections.".into());
            }
            Some("0") => return check(State::Attention, format!("Firewall is off. {}", setting.advice)),
            _ => {}
        }
    }
    let moving = output.lines().find(|l| l.to_lowercase().contains("in progress"));
    if let Some(line) = moving.filter(|_| setting.path == FILEVAULT.path) {
        return check(State::Information, format!("{} Check again when it finishes.", line.trim()));
    }
    let value = output.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if value == setting.enabled {
        check(State::Passed, value.into())
    } else if value == setting.disabled {
        check(State::Attention, format!("{value} {}", setting.advice))
    } else {
        let detail = "macOS returned an unrecognized or transitional status. Check System Settings.";
        check(State::Unavailable, detail.into())
    }
}

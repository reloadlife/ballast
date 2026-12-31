use plist::{Dictionary, Value as Plist};
use serde_json::json;

use super::macos::{FILEVAULT, FIREWALL, SIP, drive, read_security};
use super::*;
use crate::paths;
use crate::volumes::Mount;

fn disk(status: Option<&str>, metrics: &[(&str, i64)]) -> Dictionary {
    let mut disk = Dictionary::new();
    if let Some(status) = status {
        disk.insert("SMARTStatus".into(), status.into());
    }
    let metrics: Dictionary = metrics.iter().map(|(k, v)| ((*k).to_owned(), Plist::from(*v))).collect();
    disk.insert("SMARTDeviceSpecificKeysMayVaryNotGuaranteed".into(), Plist::Dictionary(metrics));
    disk
}

/// A folder laid out like a part of the file system.
struct Files(tempfile::TempDir);

impl Files {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (file, text) in files {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Self(dir)
    }
    fn root(&self) -> String {
        paths::from_native(self.0.path()).unwrap()
    }
}

#[test]
fn missing_smart_is_not_healthy() {
    let checks = drive(&Dictionary::new(), "disk4");
    assert_eq!((checks.len(), checks[0].state), (1, State::Unavailable));
    assert!(!checks[0].detail.contains("no SMART failure"));
}

#[test]
fn failure_and_endurance_are_separate_and_nothing_is_invented() {
    let worn = [
        ("PERCENTAGE_USED", 105),
        ("AVAILABLE_SPARE", 5),
        ("AVAILABLE_SPARE_THRESHOLD", 10),
        ("MEDIA_ERRORS_0", 3),
        ("MEDIA_ERRORS_1", 0),
    ];
    let checks = drive(&disk(Some("Failing"), &worn), "disk0");
    assert_eq!(checks.len(), 4);
    assert!(checks.iter().all(|c| c.state == State::Attention));
    let checks = drive(&disk(Some("Verified"), &[("MEDIA_ERRORS_0", 0)]), "disk0");
    assert_eq!((checks.len(), checks[0].state), (1, State::Passed));
}

#[test]
fn unexpected_security_output_is_unavailable() {
    for output in ["", "System Integrity Protection status: unknown (Custom Configuration).", "not enabled"] {
        assert_eq!(read_security(&SIP, output).state, State::Unavailable, "{output}");
    }
    assert_eq!(read_security(&SIP, "System Integrity Protection status: enabled.\nmore").state, State::Passed);
    for (output, state) in [
        ("Firewall is enabled. (State = 1)", State::Passed),
        ("Firewall is blocking all non-essential incoming connections. (State = 2)", State::Passed),
        ("Firewall is disabled. (State = 0)", State::Attention),
        ("Firewall (State = 10)", State::Unavailable),
    ] {
        assert_eq!(read_security(&FIREWALL, output).state, state, "{output}");
    }
    let moving = "FileVault is On.\nEncryption in progress: Percent completed = 12\n";
    assert_eq!(read_security(&FILEVAULT, moving).state, State::Information);
    assert_eq!(read_security(&FILEVAULT, "FileVault is Off.\n").state, State::Attention);
}

#[test]
fn reads_what_udisks_last_saw() {
    let ata = |updated: u64, failing: bool| {
        json!({"data": [{
            "/org/freedesktop/UDisks2/block_devices/sda": {"org.freedesktop.UDisks2.Block": {"Drive": {"type": "o", "data": "/d/A"}}},
            "/d/A": {"org.freedesktop.UDisks2.Drive.Ata": {
                "SmartUpdated": {"type": "t", "data": updated}, "SmartFailing": {"type": "b", "data": failing}}},
        }]})
    };
    assert!(
        linux::udisks(&ata(5, true), "sda").unwrap().failing && !linux::udisks(&ata(5, false), "sda").unwrap().failing
    );
    assert_eq!(linux::udisks(&ata(0, false), "sda"), None, "never read isn't healthy");
    assert_eq!(linux::udisks(&ata(5, false), "sdb"), None);
    let nvme = json!({"data": [{
        "/org/freedesktop/UDisks2/block_devices/nvme0n1": {"org.freedesktop.UDisks2.Block": {"Drive": {"data": "/d/N"}}},
        "/d/N": {"org.freedesktop.UDisks2.NVMe.Controller": {"SmartUpdated": {"data": 9}, "SmartCriticalWarning": {"data": ["spare"]}}},
    }]});
    let seen = linux::udisks(&nvme, "nvme0n1").unwrap();
    assert!(seen.failing && seen.is_nvme && seen.drive == "/d/N");
    let wear = linux::nvme_wear(&json!({"data": [{"percent_used": {"data": 3}, "avail_spare": {"data": 100}}]}));
    let checks = wear.checks("nvme0n1", "x");
    assert_eq!(checks.iter().map(|c| c.state).collect::<Vec<_>>(), [State::Information; 2]);
}

#[test]
fn reads_smartctl() {
    let answer = json!({"smart_status": {"passed": false}, "nvme_smart_health_information_log": {"media_errors": 2}});
    let (failing, wear) = linux::smartctl(&answer);
    assert_eq!((failing, wear.media_errors, wear.spare), (Some(true), Some(2), None));
    assert_eq!(linux::smartctl(&json!({})).0, None);
}

#[test]
fn linux_drives_are_the_ones_with_hardware() {
    let files = Files::new(&[
        ("sda/device/model", "Disk X  \n"),
        ("sda/size", "100"),
        ("sr0/device/model", "DVD"),
        ("sr0/size", "100"),
        ("sdb/device/model", "Reader"),
        ("sdb/size", "0\n"),
        ("loop0/size", "100"),
    ]);
    assert_eq!(linux::physical(&files.root()), [("sda".to_owned(), "Disk X".to_owned())]);
}

#[test]
fn linux_encryption_follows_what_a_disk_is_made_of() {
    let files = Files::new(&[
        ("dm-0/dm/uuid", "CRYPT-LUKS2-abc"),
        ("dm-1/dm/uuid", "LVM-abc"),
        ("dm-1/slaves/dm-0/dm/uuid", "CRYPT-LUKS2-abc"),
        ("dm-2/slaves/dm-0/dm/uuid", "CRYPT-LUKS2-abc"),
        ("dm-2/slaves/sdz/size", "1"),
        ("sdz1/size", "1"),
    ]);
    for (source, format, state) in [
        ("/dev/dm-0", "ext4", State::Passed),
        ("/dev/dm-1", "btrfs", State::Passed),
        ("/dev/dm-2", "ext4", State::Attention),
        ("/dev/sdz1", "ext4", State::Attention),
        ("/dev/unheard-of", "ext4", State::Unavailable),
        ("overlay", "overlay", State::Unavailable),
        ("tank/home", "zfs", State::Unavailable),
    ] {
        let mount = Mount { path: "/".into(), source: source.into(), format: format.into(), ..Mount::default() };
        assert_eq!(linux::encryption(Some(&mount), &files.root()).state, state, "{source}");
    }
    assert_eq!(linux::encryption(None, "/x").state, State::Unavailable);
}

#[test]
fn linux_firewall_and_updates() {
    for (ufw, active, state) in [
        (Some("# x\nENABLED=yes\n"), &[][..], State::Passed),
        (Some("ENABLED=no\n"), &["firewalld"], State::Passed),
        (Some("ENABLED=no\n"), &[], State::Attention),
        (None, &["nftables"], State::Information),
        (None, &[], State::Information),
    ] {
        assert_eq!(linux::firewall(ufw, active).state, state, "{ufw:?} {active:?}");
    }
    let off = ("etc/apt/apt.conf.d/10periodic", "APT::Periodic::Unattended-Upgrade \"0\";\n");
    let on = ("etc/apt/apt.conf.d/20auto-upgrades", "APT::Periodic::Unattended-Upgrade \"1\";\n");
    let comment = ("etc/apt/apt.conf.d/30x", "// APT::Periodic::Unattended-Upgrade \"0\";\n");
    let updates = |files: &[(&str, &str)]| linux::updates(&Files::new(files).root(), &CancelFlag::new());
    assert_eq!(updates(&[off, on, comment]).state, State::Passed);
    assert_eq!(updates(&[off]).state, State::Attention);
    assert_eq!(updates(&[comment]).state, State::Information);
    assert_eq!(updates(&[]).state, State::Unavailable);
    assert!(updates(&[on, ("run/reboot-required", "")]).detail.contains("restart"));
}

#[test]
fn windows_drives_and_encryption() {
    let answer = json!({"disks": [
        {"DeviceId": "0", "FriendlyName": "SSD", "HealthStatus": 0}, {"DeviceId": "1", "FriendlyName": "", "HealthStatus": 2},
        {"DeviceId": "2", "FriendlyName": "USB", "HealthStatus": 5}],
        "counters": [{"DeviceId": "0", "Wear": 7}, {"DeviceId": "1", "Wear": 0}]});
    let checks = windows::read_drives(&answer);
    let states: Vec<_> = checks.iter().map(|c| (c.id.as_str(), c.state)).collect();
    assert_eq!(
        states,
        [
            ("disk0-smart", State::Passed),
            ("disk0-wear", State::Information),
            ("disk1-smart", State::Attention),
            ("disk2-smart", State::Unavailable)
        ]
    );
    for (value, state) in [("1", State::Passed), ("2", State::Attention), ("", State::Unavailable)] {
        assert_eq!(windows::read_encryption(value).state, state);
    }
}

#[test]
fn windows_firewall_and_updates() {
    let on = |_: &str, _: &str| Some(1);
    let public_off = |key: &str, _: &str| Some(u32::from(!key.contains("Public")));
    let policy_on = |key: &str, _: &str| Some(u32::from(key.contains("Policies")));
    let nothing = |_: &str, _: &str| None;
    assert_eq!(windows::firewall(&on).state, State::Passed);
    assert!(windows::firewall(&public_off).detail.contains("public networks"));
    assert_eq!(windows::firewall(&policy_on).state, State::Passed);
    assert_eq!(windows::firewall(&nothing).state, State::Unavailable);

    let until = |_: &str, _: &str| Some("2026-12-31T10:00:00Z".to_owned());
    let no_text = |_: &str, _: &str| None;
    let no_number = |_: &str, _: &str| None;
    assert_eq!(windows::updates(&no_number, &no_text, 0).state, State::Passed);
    assert_eq!(windows::updates(&no_number, &until, 1_798_711_199).state, State::Attention);
    assert_eq!(windows::updates(&no_number, &until, 1_798_711_201).state, State::Passed);
    assert_eq!(windows::updates(&on, &no_text, 0).state, State::Attention);
}

#[cfg(unix)]
#[test]
fn failing_and_missing_tools_are_errors() {
    let cancel = CancelFlag::new();
    assert!(succeeded(run("/bin/sh", &["-c", "exit 3"], &cancel).unwrap()).unwrap_err().to_string().contains("exit 3"));
    assert!(run("/no/such/tool", &[], &cancel).unwrap_err().to_string().contains("isn't available"));
}

/// The real checks of whatever system this runs on.
#[test]
fn this_computer_gets_an_answer_for_everything() {
    let report = local(0, &CancelFlag::new());
    assert!(report.storage.len() >= 2 && report.security.len() >= 3, "{report:?}");
    let all = || report.storage.iter().chain(&report.security);
    let ids: std::collections::HashSet<&str> = all().map(|c| c.id.as_str()).collect();
    assert_eq!(ids.len(), all().count(), "each once");
    assert_eq!(report.storage.last().map(|c| (c.id.as_str(), c.state)), Some(("capacity", State::Passed)));
    println!("{report:#?}");
}

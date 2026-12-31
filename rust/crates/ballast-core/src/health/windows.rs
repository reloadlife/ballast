use serde_json::Value;

use super::*;
use crate::dates;

pub(super) const JOBS: &[Job] = &[
    (Section::Storage, drives),
    (Section::Security, |cancel| vec![encryption(cancel)]),
    (Section::Security, |_| vec![firewall(&registry::number)]),
    (Section::Security, |_| vec![updates(&registry::number, &registry::text, unix_now())]),
];

/// A script of Ballast's own; nothing from outside goes into one.
fn powershell(script: &str, cancel: &CancelFlag) -> Result<String> {
    let arguments = ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script];
    Ok(succeeded(run("powershell", &arguments, cancel)?)?.text())
}

/// The storage classes themselves: the friendlier commands translate what
/// they say. Only an administrator gets the counters.
const DRIVES: &str = "$from = @{ Namespace = 'root/Microsoft/Windows/Storage'; ErrorAction = 'SilentlyContinue' }; \
@{ disks = @(Get-CimInstance @from -ClassName MSFT_PhysicalDisk | Select-Object DeviceId, FriendlyName, HealthStatus); \
counters = @(Get-CimInstance @from -ClassName MSFT_StorageReliabilityCounter | Select-Object DeviceId, Wear) } | \
ConvertTo-Json -Depth 3 -Compress";

fn drives(cancel: &CancelFlag) -> Vec<Check> {
    let answer = powershell(DRIVES, cancel).and_then(|text| {
        serde_json::from_str::<Value>(text.trim())
            .map_err(|_| Error::other("Windows returned an unrecognized diagnostic format."))
    });
    let checks = answer.map(|a| read_drives(&a));
    match checks {
        Ok(checks) if !checks.is_empty() => checks,
        Ok(_) => {
            let error = Error::other("No physical drives were reported.");
            vec![Check::unavailable("drives", "Physical drives", &error)]
        }
        Err(e) => vec![Check::unavailable("drives", "Physical drives", &e)],
    }
}

pub(super) fn read_drives(answer: &Value) -> Vec<Check> {
    let list = |key: &str| answer[key].as_array().map_or(&[][..], Vec::as_slice);
    let mut checks = Vec::new();
    for disk in list("disks") {
        let Some(number) = disk["DeviceId"].as_str() else { continue };
        let id = format!("disk{number}");
        let name = disk["FriendlyName"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&id);
        // 0 healthy, 1 warning, 2 unhealthy, 5 unknown.
        let failing = match disk["HealthStatus"].as_i64() {
            Some(0) => Some(false),
            Some(1 | 2) => Some(true),
            _ => None,
        };
        let unknown = "Windows doesn't know the health of this drive or enclosure.";
        checks.push(smart(&id, name, failing, unknown, "MSFT_PhysicalDisk"));
        let counter = list("counters").iter().find(|c| c["DeviceId"].as_str() == Some(number));
        // 0 is also what a drive without a counter says.
        let used = counter.and_then(|c| c["Wear"].as_i64()).filter(|w| *w > 0);
        checks.extend(Wear { percent_used: used, ..Wear::default() }.checks(&id, "MSFT_StorageReliabilityCounter"));
    }
    checks
}

/// What File Explorer's lock icon shows; `manage-bde` needs an administrator.
const PROTECTION: &str = "(New-Object -ComObject Shell.Application).NameSpace($env:SystemDrive + '\\').Self.ExtendedProperty('System.Volume.BitLockerProtection')";

fn encryption(cancel: &CancelFlag) -> Check {
    match powershell(PROTECTION, cancel) {
        Ok(text) => read_encryption(text.trim()),
        Err(e) => Check::unavailable("encryption", "Disk encryption", &e),
    }
}

pub(super) fn read_encryption(protection: &str) -> Check {
    let (state, detail) = match protection {
        "1" => (State::Passed, "The Windows drive is encrypted."),
        "2" => (
            State::Attention,
            "The Windows drive isn't encrypted. Turn on device encryption or BitLocker in Settings › Privacy & security.",
        ),
        "3" => (State::Information, "The Windows drive is being encrypted. Check again when it finishes."),
        "4" => (State::Attention, "The Windows drive is being decrypted."),
        "5" => (State::Attention, "Encryption is suspended, so the drive's key isn't protected. Resume BitLocker."),
        _ => (State::Unavailable, "Windows doesn't say whether this drive is encrypted."),
    };
    Check::new("encryption", "Disk encryption", state, detail, "System.Volume.BitLockerProtection")
}

type Number<'a> = &'a dyn Fn(&str, &str) -> Option<u32>;
type Text<'a> = &'a dyn Fn(&str, &str) -> Option<String>;

pub(super) fn firewall(number: Number) -> Check {
    let profiles = [("DomainProfile", "work"), ("StandardProfile", "private"), ("PublicProfile", "public")];
    let states = profiles.map(|(profile, kind)| {
        // What an organization sets wins over what the person chose.
        let policy = format!(r"SOFTWARE\Policies\Microsoft\WindowsFirewall\{profile}");
        let own = format!(r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\{profile}");
        (kind, number(&policy, "EnableFirewall").or_else(|| number(&own, "EnableFirewall")))
    });
    let off: Vec<&str> = states.iter().filter(|(_, on)| *on == Some(0)).map(|(kind, _)| *kind).collect();
    let (state, detail) = if !off.is_empty() {
        let kinds = crate::text::list(&off);
        let advice = "Unless another firewall is installed, turn it on in Windows Security.";
        (State::Attention, format!("Windows Firewall is off for {kinds} networks. {advice}"))
    } else if states.iter().any(|(_, on)| on.is_none()) {
        (State::Unavailable, "Windows Firewall's settings couldn't be read.".into())
    } else {
        (State::Passed, "Windows Firewall is on.".into())
    };
    Check::new("firewall", "Firewall", state, detail, "Windows registry")
}

pub(super) fn updates(number: Number, text: Text, now: i64) -> Check {
    let off = number(r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU", "NoAutoUpdate") == Some(1);
    let paused = text(r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings", "PauseUpdatesExpiryTime")
        .filter(|until| dates::from_iso(until).is_some_and(|until| until > now));
    let (state, detail) = match paused {
        _ if off => (State::Attention, "Automatic updates are turned off by a policy.".to_owned()),
        Some(until) => {
            let day = until.get(..10).unwrap_or(&until);
            (State::Attention, format!("Updates are paused until {day}. Resume them in Settings › Windows Update."))
        }
        None => (State::Passed, "Windows installs updates by itself.".to_owned()),
    };
    Check::new("updates", "Automatic updates", state, detail, "Windows registry")
}

/// Values under HKEY_LOCAL_MACHINE.
#[cfg(windows)]
mod registry {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
    };

    fn read<T>(key: &str, name: &str, kind: u32, buffer: &mut [T]) -> bool {
        let [key, name] = [key, name].map(|t| t.encode_utf16().chain([0]).collect::<Vec<u16>>());
        let mut size = size_of_val(buffer) as u32;
        // SAFETY: both names end in NUL, and the size is the buffer's.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                name.as_ptr(),
                kind | RRF_SUBKEY_WOW6464KEY,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        status == ERROR_SUCCESS
    }

    pub fn number(key: &str, name: &str) -> Option<u32> {
        let mut value = [0u32];
        read(key, name, RRF_RT_REG_DWORD, &mut value).then_some(value[0])
    }

    pub fn text(key: &str, name: &str) -> Option<String> {
        let mut buffer = [0u16; 128];
        read(key, name, RRF_RT_REG_SZ, &mut buffer)
            .then(|| String::from_utf16_lossy(buffer.split(|c| *c == 0).next().unwrap_or(&[])))
    }
}

#[cfg(not(windows))]
mod registry {
    pub fn number(_key: &str, _name: &str) -> Option<u32> {
        None
    }
    pub fn text(_key: &str, _name: &str) -> Option<String> {
        None
    }
}

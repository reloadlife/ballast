//! What Windows' registry holds about installed and started programs, read
//! once into values. Elsewhere there's none of it.

use std::collections::HashMap;

use super::Program;
use crate::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) enum Data {
    Text(String),
    Number(u32),
}

/// One uninstall key.
#[derive(Debug, Clone, Default)]
pub(super) struct Entry {
    /// "computer", "computer (32-bit)" or "account".
    pub scope: &'static str,
    pub key: String,
    pub values: HashMap<&'static str, Data>,
}

impl Entry {
    pub fn text(&self, name: &str) -> &str {
        match self.values.get(name) {
            Some(Data::Text(text)) => text,
            _ => "",
        }
    }
    pub fn number(&self, name: &str) -> Option<u32> {
        match self.values.get(name) {
            Some(Data::Number(number)) => Some(*number),
            _ => None,
        }
    }
    /// Which key it is, of all of them.
    pub fn id(&self) -> String {
        format!("{}: {}", self.scope, self.key)
    }
}

/// A packaged app, or a part of one.
#[derive(Debug, Clone, Default)]
pub(super) struct Package {
    /// "Name_1.0.0.0_x64__8wekyb3d8bbwe"
    pub full: String,
    pub folder: String,
    pub installed: Option<i64>,
    /// The names of its apps in the Start menu.
    pub apps: Vec<String>,
}

#[derive(Debug, Default)]
pub(super) struct Registry {
    pub entries: Vec<Entry>,
    /// Programs, shortcuts and app identifiers with when Explorer last
    /// started each.
    pub opened: Vec<(String, i64)>,
    /// Command lines that run when someone logs in.
    pub starts: Vec<String>,
    /// This account's packages.
    pub packages: Vec<Package>,
    /// The families of packages that a Linux system of WSL came with.
    pub distros: Vec<String>,
    /// Folders by the environment variable that names them.
    pub folders: HashMap<&'static str, String>,
}

#[cfg(not(windows))]
mod system {
    use super::*;

    pub fn read() -> Registry {
        Registry::default()
    }
    pub fn system_folder() -> Option<String> {
        None
    }
    pub fn has(_program: &Program) -> bool {
        true
    }
    pub fn has_family(_family: &str) -> bool {
        true
    }
    pub fn launch(program: &str, _arguments: &[String]) -> Result<()> {
        Err(crate::Error::other(format!("{program} only runs on Windows.")))
    }
}

#[cfg(windows)]
mod system {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_BINARY,
        RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegGetValueW, RegOpenKeyExW,
    };
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHLoadIndirectString, ShellExecuteExW,
    };

    use super::super::{Source, windows};
    use super::*;

    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Programs, and shortcuts.
    const OPENED: [&str; 2] = ["{CEBFF5CD-ACE2-4F4F-9178-9926F41749EA}", "{F4E57C4B-2036-45F0-A9AB-443BCFE33D9F}"];
    const PACKAGES: &str =
        r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository";

    const TEXTS: [&str; 9] = [
        "DisplayName",
        "DisplayVersion",
        "DisplayIcon",
        "InstallLocation",
        "InstallDate",
        "UninstallString",
        "ParentKeyName",
        "ReleaseType",
        "Publisher",
    ];
    const NUMBERS: [&str; 4] = ["EstimatedSize", "SystemComponent", "NoRemove", "WindowsInstaller"];

    const DISTROS: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";

    const SCOPES: [(&str, HKEY, u32); 3] = [
        ("computer", HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        ("computer (32-bit)", HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        ("account", HKEY_CURRENT_USER, 0),
    ];

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }
    fn text(wide: &[u16]) -> String {
        String::from_utf16_lossy(wide.split(|c| *c == 0).next().unwrap_or(&[]))
    }

    /// An open key, closed when dropped.
    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: opened by `open`, and closed once.
            unsafe { RegCloseKey(self.0) };
        }
    }

    impl Key {
        fn open(root: HKEY, path: &str, view: u32) -> Option<Self> {
            let path = wide(path);
            let mut key: HKEY = null_mut();
            // SAFETY: the path ends in NUL, and the key is closed on drop.
            let status = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ | view, &mut key) };
            (status == ERROR_SUCCESS).then_some(Self(key))
        }

        fn keys(&self) -> Vec<String> {
            let mut names = Vec::new();
            for index in 0.. {
                let mut name = [0u16; 256];
                let mut length = name.len() as u32;
                // SAFETY: the length is the buffer's; the rest isn't wanted.
                let status = unsafe {
                    RegEnumKeyExW(
                        self.0,
                        index,
                        name.as_mut_ptr(),
                        &mut length,
                        null_mut(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                    )
                };
                if status != ERROR_SUCCESS {
                    break;
                }
                names.push(text(&name));
            }
            names
        }

        /// Every value with its kind and bytes, but those over 4 KB.
        fn values(&self) -> Vec<(String, u32, Vec<u8>)> {
            let mut values = Vec::new();
            for index in 0.. {
                let mut name = [0u16; 1024];
                let mut length = name.len() as u32;
                let mut bytes = [0u8; 4096];
                let mut size = bytes.len() as u32;
                let mut kind = 0;
                // SAFETY: both sizes are their buffers'.
                let status = unsafe {
                    RegEnumValueW(
                        self.0,
                        index,
                        name.as_mut_ptr(),
                        &mut length,
                        null_mut(),
                        &mut kind,
                        bytes.as_mut_ptr(),
                        &mut size,
                    )
                };
                match status {
                    ERROR_SUCCESS => values.push((text(&name), kind, bytes[..size as usize].to_vec())),
                    ERROR_MORE_DATA => {}
                    _ => break,
                }
            }
            values
        }

        fn text(&self, name: &str) -> Option<String> {
            let name = wide(name);
            let mut buffer = [0u16; 2048];
            let mut size = size_of_val(&buffer) as u32;
            // SAFETY: the name ends in NUL, and the size is the buffer's.
            let status = unsafe {
                let to = buffer.as_mut_ptr().cast();
                RegGetValueW(self.0, null(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), to, &mut size)
            };
            (status == ERROR_SUCCESS).then(|| text(&buffer))
        }

        fn number(&self, name: &str) -> Option<u32> {
            let name = wide(name);
            let mut number = 0u32;
            let mut size = 4;
            // SAFETY: as above.
            let status = unsafe {
                let to = (&raw mut number).cast();
                RegGetValueW(self.0, null(), name.as_ptr(), RRF_RT_REG_DWORD, null_mut(), to, &mut size)
            };
            (status == ERROR_SUCCESS).then_some(number)
        }
    }

    /// "C:\Windows\System32", as Windows itself says.
    pub fn system_folder() -> Option<String> {
        let mut buffer = [0u16; 260];
        // SAFETY: the length is the buffer's.
        let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        (1..buffer.len()).contains(&length).then(|| text(&buffer))
    }

    pub fn read() -> Registry {
        let mut registry = Registry::default();
        for (scope, root, view) in SCOPES {
            let Some(all) = Key::open(root, UNINSTALL, view) else { continue };
            for name in all.keys() {
                let Some(key) = Key::open(root, &format!(r"{UNINSTALL}\{name}"), view) else { continue };
                let texts = TEXTS.iter().filter_map(|n| Some((*n, Data::Text(key.text(n)?))));
                let numbers = NUMBERS.iter().filter_map(|n| Some((*n, Data::Number(key.number(n)?))));
                registry.entries.push(Entry { scope, values: texts.chain(numbers).collect(), key: name });
            }
        }
        for (_, root, view) in SCOPES {
            let values = Key::open(root, RUN, view).map(|k| k.values()).unwrap_or_default();
            let lines = values.into_iter().map(|(_, _, bytes)| {
                let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                text(&units)
            });
            registry.starts.extend(lines);
        }
        for list in OPENED {
            let path = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist\{list}\Count");
            let values = Key::open(HKEY_CURRENT_USER, &path, 0).map(|k| k.values()).unwrap_or_default();
            let known = values.iter().filter(|(_, kind, _)| *kind == REG_BINARY);
            registry.opened.extend(known.filter_map(|(name, _, bytes)| windows::decode_opened(name, bytes)));
        }
        registry.packages = packages();
        let distros = Key::open(HKEY_CURRENT_USER, DISTROS, 0).map(|k| k.keys()).unwrap_or_default();
        let family =
            |id: String| Key::open(HKEY_CURRENT_USER, &format!(r"{DISTROS}\{id}"), 0)?.text("PackageFamilyName");
        registry.distros = distros.into_iter().filter_map(family).filter(|f| !f.is_empty()).collect();
        for name in
            ["ProgramW6432", "ProgramFiles(x86)", "SystemRoot", "LOCALAPPDATA", "APPDATA", "USERPROFILE", "ProgramData"]
        {
            if let Ok(folder) = std::env::var(name) {
                registry.folders.insert(name, folder);
            }
        }
        if let Some(system) = system_folder() {
            registry.folders.insert("System", system);
        }
        if let Some(own) = registry.folders.get("LOCALAPPDATA").map(|f| format!(r"{f}\Programs")) {
            registry.folders.insert("UserProgramFiles", own);
        }
        registry
    }

    /// The names of this account's packages.
    fn package_names() -> Vec<String> {
        Key::open(HKEY_CURRENT_USER, &format!(r"{PACKAGES}\Packages"), 0).map(|k| k.keys()).unwrap_or_default()
    }

    fn packages() -> Vec<Package> {
        // Each version has a folder of its own, made when it came.
        let came = |folder: &str| {
            let made = std::fs::metadata(folder).ok()?.created().ok()?;
            Some(made.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
        };
        let one = |full: String| {
            let key = Key::open(HKEY_CURRENT_USER, &format!(r"{PACKAGES}\Packages\{full}"), 0)?;
            let folder = key.text("PackageRootFolder")?;
            let manifest = std::fs::read_to_string(format!(r"{folder}\AppxManifest.xml")).unwrap_or_default();
            let name = full.split('_').next().unwrap_or(&full).to_owned();
            let mut apps: Vec<String> =
                windows::manifest_apps(&manifest).iter().map(|n| shown_name(n, &full, &name)).collect();
            apps.dedup();
            Some(Package { installed: came(&folder), folder, apps, full })
        };
        package_names().into_iter().filter_map(one).collect()
    }

    /// A name from a manifest in this account's language, or the package's
    /// own when Windows can't look it up.
    fn shown_name(name: &str, full: &str, package: &str) -> String {
        let Some(resource) = name.strip_prefix("ms-resource:") else { return name.to_owned() };
        let place = if resource.starts_with("//") {
            resource.to_owned()
        } else if let Some(path) = resource.strip_prefix('/') {
            format!("//{package}/{path}")
        } else if resource.contains('/') {
            format!("//{package}/{resource}")
        } else {
            format!("//{package}/Resources/{resource}")
        };
        let source = wide(&format!("@{{{full}?ms-resource:{place}}}"));
        let mut buffer = [0u16; 512];
        // SAFETY: the source ends in NUL and the length is the buffer's.
        let status = unsafe { SHLoadIndirectString(source.as_ptr(), buffer.as_mut_ptr(), 512, null_mut()) };
        Some(text(&buffer)).filter(|n| status == 0 && !n.is_empty()).unwrap_or_else(|| package.to_owned())
    }

    pub fn has(program: &Program) -> bool {
        if program.source == Source::Packaged {
            return Key::open(HKEY_CURRENT_USER, &format!(r"{PACKAGES}\Packages\{}", program.target), 0).is_some();
        }
        SCOPES.iter().any(|(scope, root, view)| {
            program.target == format!("{scope}: {}", program.id)
                && Key::open(*root, &format!(r"{UNINSTALL}\{}", program.id), *view).is_some()
        })
    }

    pub fn has_family(family: &str) -> bool {
        package_names().iter().any(|full| windows::family_of(full).is_some_and(|f| f.eq_ignore_ascii_case(family)))
    }

    /// Starts it as double-clicking it would, so Windows asks for an
    /// administrator where it needs one, and waits for it to end.
    pub fn launch(program: &str, arguments: &[String]) -> Result<()> {
        let program = wide(&program.replace('/', r"\"));
        let arguments = wide(&arguments.join(" "));
        // SAFETY: the struct says its own size and both texts outlive the
        // call; the handle is closed once.
        unsafe {
            let mut run: SHELLEXECUTEINFOW = std::mem::zeroed();
            run.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            run.fMask = SEE_MASK_NOCLOSEPROCESS;
            run.lpFile = program.as_ptr();
            run.lpParameters = arguments.as_ptr();
            run.nShow = 1;
            if ShellExecuteExW(&mut run) == 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
                    return Err(crate::Error::Cancelled);
                }
                return Err(error.into());
            }
            if !run.hProcess.is_null() {
                WaitForSingleObject(run.hProcess, INFINITE);
                CloseHandle(run.hProcess);
            }
        }
        Ok(())
    }
}

pub(super) use system::{has, has_family, launch, read, system_folder};

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_SZ, RegCloseKey,
    RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};

use super::{InstalledApp, RunningApp};
use crate::paths;

fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Every program that isn't part of Windows, once each.
pub(super) fn running() -> Vec<RunningApp> {
    let mut found: Vec<RunningApp> = Vec::new();
    // SAFETY: the entry says its own size, and the handles are closed.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 {
            let (pid, file) = (entry.th32ProcessID, text(&entry.szExeFile));
            let name = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(&file).to_owned();
            let path = program(pid);
            let is_system = path.to_lowercase().starts_with("c:/windows/");
            let known = found.iter().any(|a| a.name == name && a.path == path);
            if pid > 4 && pid != std::process::id() && !name.is_empty() && !is_system && !known {
                found.push(RunningApp { id: name.clone(), name, pid, path });
            }
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    found
}

fn program(pid: u32) -> String {
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: the length is the buffer's, and the handle is closed.
    let ok = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return String::new();
        }
        let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length);
        CloseHandle(process);
        ok
    };
    if ok == 0 { String::new() } else { paths::normalize_separators(&text(&buffer[..length as usize])).into_owned() }
}

/// What Settings › Apps lists.
pub(super) fn installed() -> Vec<InstalledApp> {
    let mut found: Vec<InstalledApp> = Vec::new();
    for (root, view) in
        [(HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY), (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY), (HKEY_CURRENT_USER, 0)]
    {
        let path = wide(r"Software\Microsoft\Windows\CurrentVersion\Uninstall");
        // SAFETY: names are NUL-terminated, sizes are the buffers', and
        // every opened key is closed.
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ | view, &mut key) != ERROR_SUCCESS {
                continue;
            }
            for index in 0.. {
                let mut name = [0u16; 256];
                let mut length = name.len() as u32;
                let none: *mut u8 = std::ptr::null_mut();
                if RegEnumKeyExW(
                    key,
                    index,
                    name.as_mut_ptr(),
                    &mut length,
                    none.cast(),
                    none.cast(),
                    none.cast(),
                    none.cast(),
                ) != ERROR_SUCCESS
                {
                    break;
                }
                let mut app: HKEY = std::ptr::null_mut();
                if RegOpenKeyExW(key, name.as_ptr(), 0, KEY_READ | view, &mut app) != ERROR_SUCCESS {
                    continue;
                }
                if let Some(title) = value(app, "DisplayName").filter(|t| !t.is_empty()) {
                    let app = InstalledApp { name: title, id: text(&name) };
                    if !found.contains(&app) {
                        found.push(app);
                    }
                }
                RegCloseKey(app);
            }
            RegCloseKey(key);
        }
    }
    found
}

/// SAFETY: `key` must be open.
unsafe fn value(key: HKEY, name: &str) -> Option<String> {
    let name = wide(name);
    let mut buffer = [0u16; 512];
    let mut size = size_of_val(&buffer) as u32;
    let mut kind = 0;
    // SAFETY: the size is the buffer's in bytes.
    let status = unsafe {
        RegQueryValueExW(key, name.as_ptr(), std::ptr::null(), &mut kind, buffer.as_mut_ptr().cast(), &mut size)
    };
    (status == ERROR_SUCCESS && kind == REG_SZ).then(|| text(&buffer))
}

//! Windows: one call lists every process with its figures, so watching
//! opens no process twice.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use windows_sys::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, FILETIME, GENERIC_ACCESS_RIGHTS, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM,
    UNICODE_STRING,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    GetIfTable2, IP_ADAPTER_ADDRESSES_LH, MIB_IF_TABLE2,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{DISK_PERFORMANCE, IOCTL_DISK_PERFORMANCE};
use windows_sys::Win32::System::Memory::{
    CreateMemoryResourceNotification, LowMemoryResourceNotification, QueryMemoryResourceNotification,
};
use windows_sys::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCloseQuery,
    PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows_sys::Win32::System::Power::{CallNtPowerInformation, SYSTEM_BATTERY_STATE, SystemBatteryState};
use windows_sys::Win32::System::ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::SystemInformation::{
    GetSystemCpuSetInformation, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessHandleCount, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

use super::math::Ticks;
use super::snapshot::{Battery, Memory, Pressure, Program};
use super::stop::Action;
use super::thermal::{FanControl, Sensor, SensorGroup, ThermalLevel, Thermals, is_plausible};
use super::{Counted, Details, Paced, Raw, Traffic};
use crate::{Error, Result, paths};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn text(wide: &[u16]) -> String {
    String::from_utf16_lossy(&wide[..wide.iter().position(|c| *c == 0).unwrap_or(wide.len())])
}

/// A handle that's closed when dropped.
struct Owned(HANDLE);

// SAFETY: a handle belongs to the process, not to a thread.
unsafe impl Send for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: ours, and not used again.
        unsafe { CloseHandle(self.0) };
    }
}

// The classes and structs of `NtQuerySystemInformation` that Windows itself
// uses for Task Manager. They haven't changed since Windows Vista.
const PROCESSES: SYSTEM_INFORMATION_CLASS = 5;
const PROCESSORS: SYSTEM_INFORMATION_CLASS = 8;
const PAGE_FILES: SYSTEM_INFORMATION_CLASS = 18;

#[repr(C)]
struct ProcessInfo {
    next: u32,
    threads: u32,
    private: i64,
    hard_faults: u32,
    most_threads: u32,
    cycles: u64,
    created: i64,
    user: i64,
    kernel: i64,
    name: UNICODE_STRING,
    priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    unique: usize,
    peak_virtual: usize,
    virtual_size: usize,
    faults: u32,
    peak_working_set: usize,
    working_set: usize,
}

#[repr(C)]
struct ThreadInfo {
    times: [i64; 3],
    waited: u32,
    start: usize,
    id: [usize; 2],
    priority: [i32; 2],
    switches: u32,
    state: u32,
    reason: u32,
}

/// Where the threads follow, on 64 bits.
#[cfg(target_pointer_width = "64")]
const THREADS_AT: usize = 256;

#[repr(C)]
struct ProcessorInfo {
    idle: i64,
    /// Includes the idle time.
    kernel: i64,
    user: i64,
    other: [i64; 2],
    interrupts: u32,
}

#[repr(C)]
struct PageFile {
    next: u32,
    total: u32,
    used: u32,
    peak: u32,
    name: UNICODE_STRING,
}

/// Bytes, aligned for the structs in them.
#[derive(Default)]
struct Buffer(Vec<u64>);

impl Buffer {
    /// The answer's length in bytes, with room made as needed.
    fn query(&mut self, class: SYSTEM_INFORMATION_CLASS) -> Option<usize> {
        const TOO_SMALL: i32 = 0xC000_0004_u32 as i32;
        if self.0.is_empty() {
            self.0.resize(512, 0);
        }
        for _ in 0..8 {
            let mut length = 0;
            // Windows refuses room for a part of a processor's struct.
            let room = size_of_val(self.0.as_slice());
            let size = (room - room % size_of::<ProcessorInfo>()) as u32;
            // SAFETY: no more than the buffer's size.
            match unsafe { NtQuerySystemInformation(class, self.0.as_mut_ptr().cast(), size, &mut length) } {
                0 => return Some((length as usize).min(size as usize)),
                // New processes may start before the next try.
                TOO_SMALL => self.0.resize((length.max(size) as usize / 8 * 5 / 4) + 512, 0),
                _ => return None,
            }
        }
        None
    }

    /// The struct at `offset`, if all of it is within `length`.
    fn at<T>(&self, offset: usize, length: usize) -> Option<&T> {
        // SAFETY: within the buffer, which outlives the reference. All of
        // these structs are plain numbers and pointers that nobody follows
        // unchecked, and Windows aligns them.
        (offset + size_of::<T>() <= length && offset.is_multiple_of(align_of::<T>()))
            .then(|| unsafe { &*self.0.as_ptr().byte_add(offset).cast::<T>() })
    }
}

pub(super) struct Source {
    buffer: Buffer,
    session: u32,
    page: u64,
    /// Signalled while Windows is short of memory.
    low: Option<Owned>,
    /// The process that holds compressed memory.
    compressed: u64,
    disks: Paced<Vec<u32>>,
    addresses: Paced<Vec<(String, String)>>,
    gpu: Option<Counter>,
    zones: Option<Counter>,
}

impl Source {
    pub fn new() -> Self {
        let mut session = 0;
        // SAFETY: a plain number out, and a handle that's ours.
        let low = unsafe {
            ProcessIdToSessionId(std::process::id(), &mut session);
            CreateMemoryResourceNotification(LowMemoryResourceNotification)
        };
        Self {
            buffer: Buffer::default(),
            session,
            page: performance().map_or(4096, |p| p.PageSize as u64),
            low: (!low.is_null()).then_some(Owned(low)),
            compressed: 0,
            disks: Paced::every(60),
            addresses: Paced::every(15),
            gpu: Counter::open(r"\GPU Engine(*engtype_3D)\Utilization Percentage"),
            zones: Counter::open(ZONES),
        }
    }

    pub fn cores(&mut self, cores: &mut Vec<Ticks>) {
        /// To milliseconds, so 32 bits wrap only after weeks.
        const UNIT: i64 = 10_000;
        cores.clear();
        let Some(length) = self.buffer.query(PROCESSORS) else { return };
        for offset in (0..length).step_by(size_of::<ProcessorInfo>()) {
            let Some(core) = self.buffer.at::<ProcessorInfo>(offset, length) else { break };
            cores.push(Ticks {
                user: (core.user / UNIT) as u32,
                system: (core.kernel / UNIT - core.idle / UNIT) as u32,
                idle: (core.idle / UNIT) as u32,
                nice: 0,
            });
        }
    }

    pub fn memory(&mut self) -> Memory {
        // SAFETY: the struct says its own size.
        let status = unsafe {
            let mut status: MEMORYSTATUSEX = zeroed();
            status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            GlobalMemoryStatusEx(&mut status);
            status
        };
        let mut memory = Memory {
            total: status.ullTotalPhys,
            used: status.ullTotalPhys.saturating_sub(status.ullAvailPhys),
            compressed: self.compressed,
            ..Memory::default()
        };
        if let Some(performance) = performance() {
            memory.wired = performance.KernelTotal as u64 * self.page;
            memory.cached = performance.SystemCache as u64 * self.page;
        }
        memory.app = memory.used.saturating_sub(memory.wired + memory.compressed);
        if let Some(length) = self.buffer.query(PAGE_FILES) {
            let mut offset = 0;
            while let Some(file) = self.buffer.at::<PageFile>(offset, length) {
                memory.swap_total += u64::from(file.total) * self.page;
                memory.swap_used += u64::from(file.used) * self.page;
                if file.next == 0 {
                    break;
                }
                offset += file.next as usize;
            }
        }
        let mut is_low = 0;
        if let Some(low) = &self.low {
            // SAFETY: the handle is open.
            unsafe { QueryMemoryResourceNotification(low.0, &mut is_low) };
        }
        let committed = 1.0 - status.ullAvailPageFile as f64 / status.ullTotalPageFile.max(1) as f64;
        memory.pressure = pressure(is_low != 0, memory.used_share(), committed);
        memory
    }

    pub fn network(&mut self) -> Traffic {
        const UP: i32 = 1;
        let mut traffic = Traffic::default();
        let mut table: *mut MIB_IF_TABLE2 = null_mut();
        // SAFETY: the table is ours until it's freed, and has as many rows
        // as it says.
        unsafe {
            if GetIfTable2(&mut table) != ERROR_SUCCESS || table.is_null() {
                return traffic;
            }
            let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
            for row in rows {
                // Bit 0 is "has hardware"; the others are drivers' layers
                // over it, which count the same bytes again.
                let flags = row.InterfaceAndOperStatusFlags._bitfield;
                if flags & 1 != 0 && flags & 2 == 0 && row.OperStatus == UP {
                    traffic.add(&text(&row.Alias), row.InOctets, row.OutOctets);
                }
            }
            FreeMibTable(table.cast());
        }
        let known = self.addresses.get(std::time::Instant::now(), addresses);
        let of = |name: &str| known.iter().find(|(n, _)| n == name);
        if let Some((name, address)) = of(&traffic.interface).or_else(|| traffic.others.iter().find_map(|n| of(n))) {
            (traffic.interface, traffic.address) = (name.clone(), Some(address.clone()));
        }
        traffic
    }

    pub fn disk(&mut self) -> Option<Counted> {
        let disks =
            self.disks.get(std::time::Instant::now(), || (0..32).filter(|n| disk_bytes(*n).is_some()).collect());
        let each = disks.iter().filter_map(|n| disk_bytes(*n));
        each.reduce(|sum, disk| (sum.0 + disk.0, sum.1 + disk.1))
    }

    /// The busiest card's 3D engines, over all programs.
    pub fn gpu(&mut self) -> Option<f64> {
        let values = self.gpu.as_mut()?.values(2)?;
        (!values.is_empty()).then(|| (values.iter().map(|(_, v)| v).sum::<f64>() / 100.0).clamp(0.0, 1.0))
    }

    pub fn battery(&mut self) -> Option<Battery> {
        // SAFETY: the size is the struct's; Windows fills in plain numbers.
        let state = unsafe {
            let mut state: SYSTEM_BATTERY_STATE = zeroed();
            let size = size_of::<SYSTEM_BATTERY_STATE>() as u32;
            if CallNtPowerInformation(SystemBatteryState, null(), 0, (&raw mut state).cast(), size) != 0 {
                return None;
            }
            state
        };
        if !state.BatteryPresent || state.MaxCapacity == 0 {
            return None;
        }
        let share = f64::from(state.RemainingCapacity) / f64::from(state.MaxCapacity);
        let rate = Some(state.Rate as i32).filter(|r| *r != 0 && *r != i32::MIN);
        let hours = |amount: u32| Some(f64::from(amount) / f64::from(rate?.abs()));
        let hours = if state.Charging {
            hours(state.MaxCapacity.saturating_sub(state.RemainingCapacity))
        } else {
            hours(state.RemainingCapacity).filter(|_| state.Discharging)
        };
        Some(Battery {
            percent: ((share * 100.0).round() as i64).clamp(0, 100),
            charging: state.Charging,
            plugged_in: state.AcOnLine,
            minutes_left: hours.map(|h| (h * 60.0).round() as i64).filter(|m| *m > 0),
            watts: rate.map(|mw| f64::from(mw) / 1000.0),
            ..Battery::default()
        })
    }

    pub fn thermals(&mut self) -> Thermals {
        Thermals { sensors: self.zones.as_mut().map(zones).unwrap_or_default(), fans: Vec::new() }
    }

    pub fn thermal_state(&mut self, thermals: &Thermals) -> ThermalLevel {
        thermals.level()
    }

    pub fn processes(&mut self, found: &mut Vec<Raw>) {
        let Some(length) = self.buffer.query(PROCESSES) else { return };
        let mut offset = 0;
        self.compressed = 0;
        while let Some(info) = self.buffer.at::<ProcessInfo>(offset, length) {
            let mut raw = Raw {
                pid: info.pid as u32,
                parent: info.parent as u32,
                started: info.created as u64,
                time: (info.user + info.kernel) as u64 * 100,
                // Task Manager's "Memory" column.
                memory: info.private.max(0) as u64,
                threads: info.threads,
                paused: self.is_paused(offset, info.threads, length),
                owner: info.session,
                ..Raw::default()
            };
            let name = &info.name;
            if !name.Buffer.is_null() {
                // SAFETY: the name is in the buffer Windows just filled in.
                let name = unsafe { std::slice::from_raw_parts(name.Buffer, usize::from(name.Length / 2)) };
                raw.set_name(String::from_utf16_lossy(name).as_bytes());
            }
            if raw.name.starts_with(b"Memory Compression\0") {
                self.compressed = info.working_set as u64;
            }
            // 0 is time nobody used.
            if raw.pid != 0 {
                found.push(raw);
            }
            if info.next == 0 {
                break;
            }
            offset += info.next as usize;
        }
    }

    #[cfg(target_pointer_width = "64")]
    fn is_paused(&self, offset: usize, threads: u32, length: usize) -> bool {
        const WAITING: u32 = 5;
        const SUSPENDED: u32 = 5;
        let thread = |i: usize| self.buffer.at(offset + THREADS_AT + i * size_of::<ThreadInfo>(), length);
        threads > 0
            && (0..threads as usize)
                .all(|i| thread(i).is_some_and(|t: &ThreadInfo| t.state == WAITING && t.reason == SUSPENDED))
    }

    #[cfg(not(target_pointer_width = "64"))]
    fn is_paused(&self, _offset: usize, _threads: u32, _length: usize) -> bool {
        false
    }

    pub fn program(&mut self, raw: &Raw) -> Program {
        let path = open(raw.pid, PROCESS_QUERY_LIMITED_INFORMATION).map(|p| program_path(&p)).unwrap_or_default();
        let name = raw.name();
        let file = if path.is_empty() { name.as_str() } else { paths::name(&path) };
        let file = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file);
        let own = raw.owner == self.session && !path.is_empty();
        Program { name: file.to_owned(), own, path, ..Program::default() }
    }
}

/// Windows says itself when memory runs out. Before that, it's the memory
/// promised to programs reaching what there is with the page file.
fn pressure(is_low: bool, used: f64, committed: f64) -> Pressure {
    if committed >= 0.97 || (is_low && used >= 0.97) {
        Pressure::Critical
    } else if is_low || committed >= 0.90 {
        Pressure::Warning
    } else {
        Pressure::Normal
    }
}

fn performance() -> Option<PERFORMANCE_INFORMATION> {
    let size = size_of::<PERFORMANCE_INFORMATION>() as u32;
    // SAFETY: the size is the struct's, which is plain numbers.
    unsafe {
        let mut info: PERFORMANCE_INFORMATION = zeroed();
        (K32GetPerformanceInfo(&mut info, size) != 0).then_some(info)
    }
}

/// Bytes read from and written to a disk since it was started. Asking takes
/// no access to it, so no administrator, and doesn't wake it.
fn disk_bytes(number: u32) -> Option<Counted> {
    let name = wide(&format!(r"\\.\PhysicalDrive{number}"));
    // SAFETY: the name is NUL-terminated and the size is the struct's.
    unsafe {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        let disk = CreateFileW(name.as_ptr(), 0, share, null(), OPEN_EXISTING, 0, null_mut());
        if disk == INVALID_HANDLE_VALUE {
            return None;
        }
        let disk = Owned(disk);
        let mut counted: DISK_PERFORMANCE = zeroed();
        let mut returned = 0;
        let ok = DeviceIoControl(
            disk.0,
            IOCTL_DISK_PERFORMANCE,
            null(),
            0,
            (&raw mut counted).cast(),
            size_of::<DISK_PERFORMANCE>() as u32,
            &mut returned,
            null_mut(),
        );
        (ok != 0).then_some((counted.BytesRead as u64, counted.BytesWritten as u64))
    }
}

/// IPv4 addresses by the interface's name.
fn addresses() -> Vec<(String, String)> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut buffer = vec![0u64; 4096];
    let mut found = Vec::new();
    // SAFETY: the size is the buffer's, which is aligned and outlives the
    // list in it; a second try has the room the first one asked for.
    unsafe {
        for _ in 0..2 {
            let mut size = size_of_val(buffer.as_slice()) as u32;
            let first = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            if GetAdaptersAddresses(u32::from(AF_INET), flags, null(), first, &mut size) != ERROR_SUCCESS {
                buffer.resize(size as usize / 8 + 512, 0);
                continue;
            }
            let mut adapter = first.cast_const();
            while let Some(a) = adapter.as_ref() {
                adapter = a.Next;
                let Some(address) = a.FirstUnicastAddress.as_ref() else { continue };
                let address = address.Address.lpSockaddr.cast::<SOCKADDR_IN>().read_unaligned();
                let mut name = Vec::new();
                while *a.FriendlyName.add(name.len()) != 0 {
                    name.push(*a.FriendlyName.add(name.len()));
                }
                let address = std::net::Ipv4Addr::from(address.sin_addr.S_un.S_addr.to_ne_bytes());
                found.push((String::from_utf16_lossy(&name), address.to_string()));
            }
            break;
        }
    }
    found
}

// MARK: Performance counters

/// One of the counters Performance Monitor shows, over all its instances.
struct Counter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    buffer: Vec<u64>,
    collected: u32,
}

// SAFETY: these handles are the process's too. Every use needs `&mut`, so
// there's only one at a time.
unsafe impl Send for Counter {}

impl Counter {
    fn open(path: &str) -> Option<Self> {
        let path = wide(path);
        // SAFETY: the path is NUL-terminated; the query is closed on drop.
        unsafe {
            let (mut query, mut counter) = (zeroed(), zeroed());
            if PdhOpenQueryW(null(), 0, &mut query) != 0 {
                return None;
            }
            let found = PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) == 0;
            let opened = Self { query, counter, buffer: Vec::new(), collected: 0 };
            found.then_some(opened)
        }
    }

    /// Each instance's value, once it was collected `needed` times.
    fn values(&mut self, needed: u32) -> Option<Vec<(String, f64)>> {
        const MORE_DATA: u32 = 0x8000_07D2;
        // SAFETY: the size is the buffer's in bytes; the names in it are
        // NUL-terminated and copied out while it's alive.
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            self.collected = self.collected.saturating_add(1);
            if self.collected < needed {
                return None;
            }
            for _ in 0..2 {
                let mut size = size_of_val(self.buffer.as_slice()) as u32;
                let mut count = 0;
                let first = if size == 0 { null_mut() } else { self.buffer.as_mut_ptr() };
                let first = first.cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
                match PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, first) {
                    0 if first.is_null() => return Some(Vec::new()),
                    0 => {
                        let items = std::slice::from_raw_parts(first, count as usize);
                        let valid = items.iter().filter(|i| i.FmtValue.CStatus <= 1);
                        return Some(valid.map(|i| (string(i.szName), i.FmtValue.Anonymous.doubleValue)).collect());
                    }
                    MORE_DATA => self.buffer.resize(size as usize / 8 + 64, 0),
                    _ => return None,
                }
            }
        }
        None
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        // SAFETY: ours, and not used again.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// SAFETY: `start` must be NUL-terminated.
unsafe fn string(start: *const u16) -> String {
    let mut length = 0;
    // SAFETY: stops at the terminator.
    unsafe {
        while *start.add(length) != 0 {
            length += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(start, length))
    }
}

/// What the firmware itself measures, in tenths of a kelvin. Many computers
/// report nothing here, or one number for the whole board.
const ZONES: &str = r"\Thermal Zone Information(*)\High Precision Temperature";

fn zones(counter: &mut Counter) -> Vec<Sensor> {
    let zones = counter.values(1).unwrap_or_default().into_iter();
    zones
        .map(|(key, value)| Sensor {
            label: format!("Thermal zone {}", key.rsplit(['.', '\\']).next().unwrap_or(&key)),
            key,
            group: SensorGroup::System,
            celsius: value / 10.0 - 273.15,
            limit: None,
        })
        .filter(|s| is_plausible(s.celsius))
        .collect()
}

struct Zones(Option<Counter>);

impl FanControl for Zones {
    fn read(&mut self) -> Thermals {
        Thermals { sensors: self.0.as_mut().map(zones).unwrap_or_default(), fans: Vec::new() }
    }
    fn hold(&mut self, _index: usize, _speed: super::thermal::Speed) -> Result<()> {
        Err(Error::other(NO_DRIVER))
    }
    fn release(&mut self, _only: Option<&[usize]>) -> Result<()> {
        Ok(())
    }
    fn note(&self, _index: usize) -> String {
        String::new()
    }
    fn recall(&mut self, _note: &str) -> Option<usize> {
        None
    }
}

const NO_DRIVER: &str = "Windows shows programs no fans and, at most, the firmware's own temperatures. Processor, graphics and disk sensors need a driver, which Ballast doesn't install.";

pub(super) fn fan_control() -> Result<Box<dyn FanControl>> {
    Ok(Box::new(Zones(Counter::open(ZONES))))
}

pub(super) fn missing_sensors() -> Option<&'static str> {
    Some(NO_DRIVER)
}

// MARK: The computer

pub(super) fn uptime() -> f64 {
    // SAFETY: takes nothing and can't fail.
    unsafe { GetTickCount64() as f64 / 1000.0 }
}

/// Windows has no such figure.
pub(super) fn load() -> Option<[f64; 3]> {
    None
}

pub(super) fn core_kinds() -> (usize, usize) {
    const CLASS_AT: usize = 18;
    let mut length = 0;
    // SAFETY: the first call only asks for the size, which the second has.
    // Each entry starts with its own length.
    let bytes = unsafe {
        GetSystemCpuSetInformation(null_mut(), 0, &mut length, null_mut(), 0);
        let mut buffer = vec![0u64; length as usize / 8 + 1];
        let size = length;
        if GetSystemCpuSetInformation(buffer.as_mut_ptr().cast(), size, &mut length, null_mut(), 0) == 0 {
            return (0, 0);
        }
        buffer.iter().flat_map(|n| n.to_ne_bytes()).take(length as usize).collect::<Vec<u8>>()
    };
    let mut classes = Vec::new();
    let mut rest = bytes.as_slice();
    while let (Some(size), Some(class)) = (rest.first_chunk::<4>(), rest.get(CLASS_AT)) {
        classes.push(*class);
        rest = rest.get((u32::from_ne_bytes(*size) as usize).max(CLASS_AT + 1)..).unwrap_or_default();
    }
    let fast = classes.iter().max().map_or(0, |best| classes.iter().filter(|c| *c == best).count());
    if fast == classes.len() { (0, 0) } else { (fast, classes.len() - fast) }
}

pub(super) fn chip() -> Option<String> {
    let (key, value) = (wide(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"), wide("ProcessorNameString"));
    let mut name = [0u16; 256];
    let mut size = size_of_val(&name) as u32;
    // SAFETY: the names are NUL-terminated and the size is the buffer's.
    let status = unsafe {
        let (key, value) = (key.as_ptr(), value.as_ptr());
        RegGetValueW(HKEY_LOCAL_MACHINE, key, value, RRF_RT_REG_SZ, null_mut(), name.as_mut_ptr().cast(), &mut size)
    };
    (status == ERROR_SUCCESS).then(|| text(&name).trim().to_owned())
}

// MARK: One process

fn open(pid: u32, access: GENERIC_ACCESS_RIGHTS) -> Option<Owned> {
    // SAFETY: the handle is ours, closed on drop.
    let process = unsafe { OpenProcess(access, 0, pid) };
    (!process.is_null()).then_some(Owned(process))
}

fn program_path(process: &Owned) -> String {
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    // SAFETY: the length is the buffer's.
    let ok = unsafe { QueryFullProcessImageNameW(process.0, 0, path.as_mut_ptr(), &mut length) };
    if ok == 0 { String::new() } else { paths::normalize_separators(&text(&path[..length as usize])).into_owned() }
}

/// When it was started, then its user and kernel time, in 100 nanoseconds.
fn times(process: &Owned) -> Option<[u64; 3]> {
    let none = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut ended, mut kernel, mut user) = (none, none, none, none);
    // SAFETY: the structs outlive the call.
    let ok = unsafe { GetProcessTimes(process.0, &mut created, &mut ended, &mut kernel, &mut user) };
    let number = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    (ok != 0).then(|| [number(created), number(user), number(kernel)])
}

fn started_of(process: &Owned) -> Option<u64> {
    const STILL_RUNNING: u32 = 259;
    let mut code = 0;
    // SAFETY: the handle is open. An ended process stays known while anyone
    // has a handle to it.
    let running = unsafe { GetExitCodeProcess(process.0, &mut code) } != 0 && code == STILL_RUNNING;
    times(process).filter(|_| running).map(|t| t[0])
}

pub(super) fn started(pid: u32) -> Option<u64> {
    started_of(&open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?)
}

pub(super) fn signal(pid: u32, started: u64, action: Action) -> Result<()> {
    match action {
        Action::Quit => close_windows(pid),
        Action::Force => {
            // While the handle is open, the number can't be used again.
            let process = open(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION)
                .ok_or_else(|| Error::from(std::io::Error::last_os_error()))?;
            if started_of(&process) != Some(started) {
                return Err(Error::other("It has already ended."));
            }
            // SAFETY: the handle has the right for this.
            if unsafe { TerminateProcess(process.0, 1) } == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(())
        }
        Action::Pause | Action::Resume => Err(Error::other("Windows gives programs no way to pause another one.")),
    }
}

struct Closing {
    pid: u32,
    asked: usize,
}

/// Asks every window to close, as its own button would.
fn close_windows(pid: u32) -> Result<()> {
    unsafe extern "system" fn each(window: HWND, closing: LPARAM) -> i32 {
        // SAFETY: `closing` is the struct below, alive for the whole call.
        unsafe {
            let closing = &mut *(closing as *mut Closing);
            let mut owner = 0;
            GetWindowThreadProcessId(window, &mut owner);
            let is_main = IsWindowVisible(window) != 0 && GetWindow(window, GW_OWNER).is_null();
            if owner == closing.pid && is_main && PostMessageW(window, WM_CLOSE, 0, 0) != 0 {
                closing.asked += 1;
            }
        }
        1
    }
    let mut closing = Closing { pid, asked: 0 };
    // SAFETY: the callback gets the struct only during this call.
    unsafe { EnumWindows(Some(each), &raw mut closing as LPARAM) };
    if closing.asked > 0 { Ok(()) } else { Err(Error::other("It has no window to close, so it can only be forced.")) }
}

pub(super) fn details(pid: u32) -> Details {
    let Some(process) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return Details::default() };
    let mut handles = 0;
    // SAFETY: the handle is open.
    let ok = unsafe { GetProcessHandleCount(process.0, &mut handles) } != 0;
    let times = times(&process);
    let seconds = |t: u64| t as f64 / 1e7;
    Details {
        arguments: command_line(&process).into_iter().collect(),
        open_files: ok.then_some(handles as usize),
        user_seconds: times.map(|t| seconds(t[1])),
        system_seconds: times.map(|t| seconds(t[2])),
    }
}

/// All of it in one piece: how it's split is up to each program.
fn command_line(process: &Owned) -> Option<String> {
    const COMMAND_LINE: i32 = 60;
    let mut buffer = vec![0u64; 16 << 10];
    let mut length = 0;
    // SAFETY: the size is the buffer's; the answer is a string that points
    // into it.
    unsafe {
        let size = size_of_val(buffer.as_slice()) as u32;
        let status = windows_sys::Wdk::System::Threading::NtQueryInformationProcess(
            process.0,
            COMMAND_LINE,
            buffer.as_mut_ptr().cast::<c_void>(),
            size,
            &mut length,
        );
        let line = &*buffer.as_ptr().cast::<UNICODE_STRING>();
        if status != 0 || line.Buffer.is_null() {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(line.Buffer, usize::from(line.Length / 2))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structs_are_laid_out_as_windows_does() {
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(std::mem::offset_of!(ProcessInfo, name), 56);
            assert_eq!(std::mem::offset_of!(ProcessInfo, pid), 80);
            assert_eq!(std::mem::offset_of!(ProcessInfo, working_set), 144);
            assert_eq!(size_of::<ThreadInfo>(), 80);
        }
        assert_eq!(size_of::<ProcessorInfo>(), 48);
    }

    #[test]
    fn pressure_comes_from_windows_and_from_what_was_promised() {
        assert_eq!(pressure(false, 0.95, 0.5), Pressure::Normal);
        assert_eq!(pressure(true, 0.95, 0.5), Pressure::Warning);
        assert_eq!(pressure(false, 0.5, 0.92), Pressure::Warning);
        assert_eq!(pressure(false, 0.5, 0.98), Pressure::Critical);
    }
}

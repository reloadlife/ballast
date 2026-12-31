//! macOS: the kernel's own counters, IOKit and AppleSMC, as the app reads
//! them. No `ps`, no `top`, no `powermetrics`.

use std::ffi::{c_char, c_void};
use std::mem::{MaybeUninit, size_of};
use std::ptr::null_mut;

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{class, msg_send};

use super::math::Ticks;
use super::smc::{Info, Smc, Wire};
use super::snapshot::{Battery, Memory, Pressure, Program};
use super::stop::Action;
use super::thermal::{FanControl, ThermalLevel, Thermals};
use super::{Counted, Details, Raw, Traffic, unix};
use crate::{Error, Result, paths};

type Properties = CFDictionary<CFString, CFType>;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(port: u32, matching: *mut c_void) -> u32;
    fn IOServiceGetMatchingServices(port: u32, matching: *mut c_void, found: *mut u32) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CFStringRef,
        allocator: *const c_void,
        options: u32,
    ) -> CFTypeRef;
    fn IOServiceOpen(service: u32, task: u32, kind: u32, connection: *mut u32) -> i32;
    fn IOServiceClose(connection: u32) -> i32;
    fn IOConnectCallStructMethod(
        connection: u32,
        selector: u32,
        input: *const c_void,
        input_size: usize,
        output: *mut c_void,
        output_size: *mut usize,
    ) -> i32;
    fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFTypeRef;
    fn IOPSGetPowerSourceDescription(blob: CFTypeRef, source: CFTypeRef) -> CFTypeRef;
}

unsafe extern "C" {
    static mach_task_self_: u32;
    fn mach_host_self() -> u32;
    fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
}

/// Nanoseconds in a tick of the processor's clock, as a fraction.
fn clock() -> (u64, u64) {
    let mut info = [1, 1];
    // SAFETY: the struct is two such numbers.
    unsafe { mach_timebase_info(&mut info) };
    (u64::from(info[0].max(1)), u64::from(info[1].max(1)))
}

/// Something in the I/O registry, released when dropped.
struct Service(u32);

impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: ours, and not used again.
        unsafe { IOObjectRelease(self.0) };
    }
}

impl Service {
    fn first(class: &std::ffi::CStr) -> Option<Self> {
        // SAFETY: the lookup consumes the matching dictionary.
        let service = unsafe {
            let matching = IOServiceMatching(class.as_ptr());
            if matching.is_null() { 0 } else { IOServiceGetMatchingService(0, matching) }
        };
        (service != 0).then_some(Self(service))
    }

    fn all(class: &std::ffi::CStr) -> impl Iterator<Item = Self> {
        let mut iterator = 0;
        // SAFETY: as above; the iterator is released with the closure.
        let ok = unsafe {
            let matching = IOServiceMatching(class.as_ptr());
            !matching.is_null() && IOServiceGetMatchingServices(0, matching, &mut iterator) == 0
        };
        let iterator = ok.then_some(Self(iterator));
        std::iter::from_fn(move || {
            // SAFETY: the iterator is alive; what it returns is ours.
            let next = unsafe { IOIteratorNext(iterator.as_ref()?.0) };
            (next != 0).then_some(Self(next))
        })
    }

    fn property(&self, name: &'static str) -> Option<CFType> {
        let key = CFString::from_static_string(name);
        // SAFETY: the value is ours to release, which `CFType` does.
        unsafe {
            let value = IORegistryEntryCreateCFProperty(self.0, key.as_concrete_TypeRef(), std::ptr::null(), 0);
            (!value.is_null()).then(|| CFType::wrap_under_create_rule(value))
        }
    }

    fn number(&self, name: &'static str) -> Option<i64> {
        self.property(name)?.downcast::<CFNumber>()?.to_i64()
    }

    fn properties(&self, name: &'static str) -> Option<Properties> {
        dictionary(&self.property(name)?)
    }
}

fn dictionary(value: &CFType) -> Option<Properties> {
    // SAFETY: checked to be a dictionary; those of IOKit have string keys.
    value
        .instance_of::<CFDictionary>()
        .then(|| unsafe { CFDictionary::wrap_under_get_rule(value.as_CFTypeRef() as CFDictionaryRef) })
}

fn number(from: &Properties, name: &'static str) -> Option<i64> {
    from.find(CFString::from_static_string(name))?.downcast::<CFNumber>()?.to_i64()
}

fn sysctl<T: Copy>(name: &std::ffi::CStr) -> Option<T> {
    let mut value = MaybeUninit::<T>::zeroed();
    let mut size = size_of::<T>();
    // SAFETY: the size is the buffer's, and callers ask for plain numbers.
    unsafe {
        let ok = libc::sysctlbyname(name.as_ptr(), value.as_mut_ptr().cast(), &mut size, null_mut(), 0) == 0;
        (ok && size > 0).then(|| value.assume_init())
    }
}

/// Fills `buffer` with what a numbered sysctl answers.
fn sysctl_into(name: &mut [i32], buffer: &mut Vec<u8>) -> bool {
    let mut size = 0;
    // SAFETY: the sizes are the buffers'; the second call writes at most
    // what the buffer has room for, and says how much.
    unsafe {
        let count = name.len() as u32;
        if libc::sysctl(name.as_mut_ptr(), count, null_mut(), &mut size, null_mut(), 0) != 0 {
            return false;
        }
        // It may have grown by the second call.
        size += size / 8 + 256;
        if buffer.len() < size {
            buffer.resize(size, 0);
        }
        size = buffer.len();
        let ok = libc::sysctl(name.as_mut_ptr(), count, buffer.as_mut_ptr().cast(), &mut size, null_mut(), 0) == 0;
        buffer.truncate(if ok { size } else { 0 });
        ok
    }
}

fn text(bytes: &[c_char]) -> Vec<u8> {
    bytes.iter().map(|c| *c as u8).take_while(|b| *b != 0).collect()
}

pub(super) struct Source {
    host: u32,
    page: u64,
    total: u64,
    clock: (u64, u64),
    own: u32,
    is_apple_silicon: bool,
    pids: Vec<i32>,
    buffer: Vec<u8>,
    names: std::collections::HashMap<u16, String>,
    addresses: unix::Addresses,
    gpu: Option<Service>,
    smc: Option<Smc<Connection>>,
}

impl Source {
    pub fn new() -> Self {
        // SAFETY: plain numbers in and out. The host port is asked for once,
        // since every time adds a reference.
        let (host, page, own) = unsafe { (mach_host_self(), libc::sysconf(libc::_SC_PAGESIZE), libc::getuid()) };
        Self {
            host,
            page: page.max(1) as u64,
            total: sysctl(c"hw.memsize").unwrap_or(0),
            clock: clock(),
            own,
            is_apple_silicon: sysctl::<i32>(c"hw.optional.arm64") == Some(1),
            pids: Vec::new(),
            buffer: Vec::new(),
            names: Default::default(),
            addresses: unix::Addresses::default(),
            gpu: Service::first(c"IOAccelerator"),
            smc: Connection::open().ok().map(Smc::new),
        }
    }

    pub fn cores(&mut self, cores: &mut Vec<Ticks>) {
        cores.clear();
        let (mut count, mut size) = (0, 0);
        let mut info: libc::processor_info_array_t = null_mut();
        // SAFETY: the kernel allocates the answer, `size` integers, in four
        // for each processor; it's given back right away.
        unsafe {
            let kind = libc::PROCESSOR_CPU_LOAD_INFO;
            if libc::host_processor_info(self.host, kind, &mut count, &mut info, &mut size) != 0 || info.is_null() {
                return;
            }
            let ticks = std::slice::from_raw_parts(info.cast::<u32>(), size as usize);
            cores.extend(ticks.as_chunks::<4>().0.iter().map(|t| Ticks {
                user: t[0],
                system: t[1],
                idle: t[2],
                nice: t[3],
            }));
            libc::vm_deallocate(mach_task_self_, info as usize, size as usize * size_of::<i32>());
        }
    }

    pub fn memory(&mut self) -> Memory {
        let mut memory = Memory { total: self.total, ..Memory::default() };
        let mut stats = MaybeUninit::<libc::vm_statistics64>::zeroed();
        let mut count = (size_of::<libc::vm_statistics64>() / size_of::<i32>()) as u32;
        // SAFETY: the count is the struct's size; an older kernel fills in
        // less, and the rest is zero.
        let stats = unsafe {
            if libc::host_statistics64(self.host, libc::HOST_VM_INFO64, stats.as_mut_ptr().cast(), &mut count) != 0 {
                return memory;
            }
            stats.assume_init()
        };
        let pages = |count: u32| u64::from(count) * self.page;
        let purgeable = pages(stats.purgeable_count);
        memory.app = pages(stats.internal_page_count).saturating_sub(purgeable);
        memory.wired = pages(stats.wire_count);
        memory.compressed = pages(stats.compressor_page_count);
        memory.cached = pages(stats.external_page_count) + purgeable;
        memory.used = (memory.app + memory.wired + memory.compressed).min(self.total);
        if let Some(swap) = sysctl::<libc::xsw_usage>(c"vm.swapusage") {
            (memory.swap_used, memory.swap_total) = (swap.xsu_used, swap.xsu_total);
        }
        let level = sysctl::<i32>(c"kern.memorystatus_vm_pressure_level").unwrap_or(1);
        memory.pressure = Pressure::from_level(i64::from(level));
        memory
    }

    /// Counters of 64 bits, which don't start over every 4 GB.
    pub fn network(&mut self) -> Traffic {
        let mut traffic = Traffic::default();
        let mut name = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
        sysctl_into(&mut name, &mut self.buffer);
        let mut at = 0;
        while let Some(rest) = self.buffer.get(at..).filter(|r| r.len() >= size_of::<libc::if_msghdr>()) {
            // SAFETY: there are enough bytes for the header, which has no
            // invalid values; it may not be aligned.
            let header = unsafe { rest.as_ptr().cast::<libc::if_msghdr>().read_unaligned() };
            if header.ifm_msglen == 0 {
                break;
            }
            at += usize::from(header.ifm_msglen);
            let ready = libc::IFF_UP | libc::IFF_RUNNING;
            if i32::from(header.ifm_type) != libc::RTM_IFINFO2 || rest.len() < size_of::<libc::if_msghdr2>() {
                continue;
            }
            // SAFETY: as above.
            let message = unsafe { rest.as_ptr().cast::<libc::if_msghdr2>().read_unaligned() };
            let (index, flags) = (message.ifm_index, message.ifm_flags);
            if flags & ready != ready {
                continue;
            }
            let name = self.names.entry(index).or_insert_with(|| interface(index));
            // Ethernet, Wi-Fi and phones, as the app counts.
            if name.starts_with("en") || name.starts_with("pdp_ip") {
                let (received, sent) = (message.ifm_data.ifi_ibytes, message.ifm_data.ifi_obytes);
                traffic.add(name, received, sent);
            }
        }
        self.addresses.describe(&mut traffic);
        traffic
    }

    pub fn disk(&mut self) -> Option<Counted> {
        let mut sum = (0, 0);
        for driver in Service::all(c"IOBlockStorageDriver") {
            let Some(statistics) = driver.properties("Statistics") else { continue };
            let bytes = |name| number(&statistics, name).unwrap_or(0) as u64;
            sum = (sum.0 + bytes("Bytes (Read)"), sum.1 + bytes("Bytes (Write)"));
        }
        Some(sum)
    }

    pub fn gpu(&mut self) -> Option<f64> {
        let statistics = self.gpu.as_ref()?.properties("PerformanceStatistics")?;
        let percent = number(&statistics, "Device Utilization %")?;
        Some((percent as f64 / 100.0).clamp(0.0, 1.0))
    }

    pub fn battery(&mut self) -> Option<Battery> {
        let source = power_source()?;
        let value = |name| number(&source, name);
        let is = |name| {
            let flag = source.find(CFString::from_static_string(name)).and_then(|v| v.downcast::<CFBoolean>());
            flag.is_some_and(bool::from)
        };
        let (current, most) = (value("Current Capacity")?, value("Max Capacity").filter(|m| *m > 0)?);
        let (charging, plugged_in) = (is("Is Charging"), string(&source, "Power Source State")? == "AC Power");
        let minutes = match (charging, plugged_in) {
            (true, _) => value("Time to Full Charge"),
            (_, false) => value("Time to Empty"),
            _ => None,
        };
        let mut battery = Battery {
            percent: ((current as f64 / most as f64 * 100.0).round() as i64).clamp(0, 100),
            charging,
            plugged_in,
            minutes_left: minutes.filter(|m| *m > 0),
            ..Battery::default()
        };
        let Some(hardware) = Service::first(c"AppleSmartBattery") else { return Some(battery) };
        let value = |name| hardware.number(name);
        let full = value("AppleRawMaxCapacity").or_else(|| value("NominalChargeCapacity"));
        battery.cycles = value("CycleCount");
        battery.health = value("DesignCapacity")
            .zip(full)
            .filter(|(design, full)| *design > 0 && *full > 0)
            .map(|(design, full)| ((full as f64 / design as f64 * 100.0).round() as i64).clamp(1, 100));
        battery.celsius = value("Temperature").map(|t| t as f64 / 100.0);
        let amperes = value("InstantAmperage").or_else(|| value("Amperage"));
        battery.watts = value("Voltage").zip(amperes).map(|(mv, ma)| mv as f64 / 1e3 * (ma as f64 / 1e3));
        battery.adapter_watts = hardware.properties("AdapterDetails").and_then(|a| number(&a, "Watts"));
        Some(battery)
    }

    pub fn thermals(&mut self) -> Thermals {
        self.smc.as_mut().map(FanControl::read).unwrap_or_default()
    }

    pub fn thermal_state(&mut self, _thermals: &Thermals) -> ThermalLevel {
        // SAFETY: the shared object lives as long as the process, and the
        // answer is a plain number.
        let state: isize = objc2::rc::autoreleasepool(|_| unsafe {
            let process: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
            msg_send![process, thermalState]
        });
        ThermalLevel::from_level(state as i64)
    }

    pub fn processes(&mut self, found: &mut Vec<Raw>) {
        // SAFETY: the size is the buffer's in bytes; what's returned is how
        // many ids there are.
        unsafe {
            let count = libc::proc_listallpids(null_mut(), 0).max(0) as usize + 64;
            self.pids.resize(count.max(self.pids.len()), 0);
            let size = size_of_val(self.pids.as_slice()) as i32;
            let count = libc::proc_listallpids(self.pids.as_mut_ptr().cast(), size).max(0) as usize;
            self.pids.truncate(count);
        }
        for pid in self.pids.iter().copied().filter(|p| *p > 0) {
            let Some(info) = task(pid) else { continue };
            let (process, task) = (&info.pbsd, &info.ptinfo);
            let mut raw = Raw {
                pid: pid as u32,
                parent: process.pbi_ppid,
                started: started_at(process),
                time: self.nanoseconds(task.pti_total_user + task.pti_total_system),
                memory: footprint(pid).filter(|f| *f > 0).unwrap_or(task.pti_resident_size),
                threads: task.pti_threadnum.max(0) as u32,
                paused: process.pbi_status == libc::SSTOP,
                owner: process.pbi_uid,
                ..Raw::default()
            };
            let name = text(&process.pbi_name);
            raw.set_name(if name.is_empty() { text(&process.pbi_comm) } else { name }.as_slice());
            found.push(raw);
        }
    }

    fn nanoseconds(&self, ticks: u64) -> u64 {
        (u128::from(ticks) * u128::from(self.clock.0) / u128::from(self.clock.1)) as u64
    }

    pub fn program(&mut self, raw: &Raw) -> Program {
        self.buffer.resize(4096, 0);
        // SAFETY: the size is the buffer's.
        let length = unsafe { libc::proc_pidpath(raw.pid as i32, self.buffer.as_mut_ptr().cast(), 4096) };
        let path = String::from_utf8_lossy(&self.buffer[..length.clamp(0, 4096) as usize]).into_owned();
        // The kernel cuts names at 31 bytes.
        let (name, file) = (raw.name(), paths::name(&path));
        let is_cut = name.len() >= 28 && file.starts_with(&name);
        Program {
            name: if name.is_empty() || is_cut { file.to_owned() } else { name },
            path,
            own: raw.owner == self.own,
            translated: self.is_apple_silicon && is_translated(raw.pid as i32),
            ..Program::default()
        }
    }
}

fn interface(index: u16) -> String {
    let mut name = [0; libc::IF_NAMESIZE];
    // SAFETY: the buffer has the size the call asks for.
    unsafe { libc::if_indextoname(u32::from(index), name.as_mut_ptr()) };
    String::from_utf8_lossy(&text(&name)).into_owned()
}

fn task(pid: i32) -> Option<libc::proc_taskallinfo> {
    let mut info = MaybeUninit::<libc::proc_taskallinfo>::uninit();
    let size = size_of::<libc::proc_taskallinfo>() as i32;
    // SAFETY: the size is the struct's, and it's read only once all of it
    // was filled in. Other accounts' processes are refused.
    unsafe {
        let got = libc::proc_pidinfo(pid, libc::PROC_PIDTASKALLINFO, 0, info.as_mut_ptr().cast(), size);
        (got == size).then(|| info.assume_init())
    }
}

fn started_at(process: &libc::proc_bsdinfo) -> u64 {
    process.pbi_start_tvsec * 1_000_000 + process.pbi_start_tvusec
}

/// What Activity Monitor shows as memory.
fn footprint(pid: i32) -> Option<u64> {
    let mut usage = MaybeUninit::<libc::rusage_info_v4>::uninit();
    // SAFETY: version 4 is the struct passed, read only once filled in.
    unsafe {
        let ok = libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, usage.as_mut_ptr().cast()) == 0;
        ok.then(|| usage.assume_init().ri_phys_footprint)
    }
}

/// Whether Rosetta runs it.
fn is_translated(pid: i32) -> bool {
    /// Where `kinfo_proc` has the process's flags.
    const FLAGS: usize = 32;
    const TRANSLATED: i32 = 0x0002_0000;
    let mut name = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
    let mut info = [0u8; 1024];
    let mut size = info.len();
    // SAFETY: the sizes are the buffers'.
    let ok = unsafe { libc::sysctl(name.as_mut_ptr(), 4, info.as_mut_ptr().cast(), &mut size, null_mut(), 0) } == 0;
    let flags = i32::from_ne_bytes(info[FLAGS..FLAGS + 4].try_into().unwrap_or_default());
    ok && size > FLAGS && flags & TRANSLATED != 0
}

fn string(from: &Properties, name: &'static str) -> Option<String> {
    Some(from.find(CFString::from_static_string(name))?.downcast::<CFString>()?.to_string())
}

/// The built-in battery's description.
fn power_source() -> Option<Properties> {
    // SAFETY: the blob and the list are ours to release, which the wrappers
    // do; descriptions belong to the blob and are retained.
    unsafe {
        let blob = IOPSCopyPowerSourcesInfo();
        if blob.is_null() {
            return None;
        }
        let _blob = CFType::wrap_under_create_rule(blob);
        let list = IOPSCopyPowerSourcesList(blob);
        if list.is_null() {
            return None;
        }
        let list: CFArray = CFArray::wrap_under_create_rule(list.cast());
        list.iter().find_map(|source| {
            let description = IOPSGetPowerSourceDescription(blob, *source);
            if description.is_null() {
                return None;
            }
            let description = dictionary(&CFType::wrap_under_get_rule(description))?;
            (string(&description, "Type")? == "InternalBattery").then_some(description)
        })
    }
}

// MARK: AppleSMC

/// What AppleSMC takes and answers, 80 bytes as its driver lays them out.
#[repr(C)]
#[derive(Default)]
struct Message {
    key: u32,
    version: [u8; 6],
    limits_version: [u16; 2],
    padding: u16,
    limits: [u32; 3],
    size: u32,
    kind: u32,
    attributes: [u8; 4],
    result: u8,
    status: u8,
    command: u8,
    unused: u8,
    number: u32,
    bytes: [u8; 32],
}

const _: () = {
    assert!(size_of::<Message>() == 80);
    assert!(std::mem::offset_of!(Message, limits) == 16);
    assert!(std::mem::offset_of!(Message, size) == 28);
    assert!(std::mem::offset_of!(Message, result) == 40);
    assert!(std::mem::offset_of!(Message, bytes) == 48);
};

struct Connection(u32);

const NOT_PRIVILEGED: i32 = 0xe000_02c1_u32 as i32;
const READ: u8 = 5;
const WRITE: u8 = 6;
const INFO: u8 = 9;

impl Connection {
    fn open() -> Result<Self> {
        let unavailable = || Error::other("AppleSMC service is unavailable on this Mac.");
        let service = Service::first(c"AppleSMC").ok_or_else(unavailable)?;
        let mut connection = 0;
        // SAFETY: the service is alive; the connection is ours to close.
        match unsafe { IOServiceOpen(service.0, mach_task_self_, 0, &mut connection) } {
            0 => Ok(Self(connection)),
            code => Err(Error::other(format!("Couldn't open AppleSMC (error {code})."))),
        }
    }

    fn call(&self, input: &Message) -> std::result::Result<Message, (i32, u8)> {
        const SELECTOR: u32 = 2;
        let mut output = Message::default();
        let mut size = size_of::<Message>();
        // SAFETY: both structs have the size and layout the driver expects.
        let code = unsafe {
            let (input, output) = ((&raw const *input).cast(), (&raw mut output).cast());
            IOConnectCallStructMethod(self.0, SELECTOR, input, size_of::<Message>(), output, &mut size)
        };
        if code == 0 && output.result == 0 { Ok(output) } else { Err((code, output.result)) }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: ours, and not used again.
        unsafe { IOServiceClose(self.0) };
    }
}

impl Wire for Connection {
    fn info(&mut self, key: u32) -> Option<Info> {
        let answer = self.call(&Message { key, command: INFO, ..Message::default() }).ok()?;
        Some((answer.size, answer.kind))
    }

    fn read(&mut self, key: u32, (size, _): Info) -> Option<[u8; 32]> {
        Some(self.call(&Message { key, size, command: READ, ..Message::default() }).ok()?.bytes)
    }

    fn write(&mut self, key: u32, (size, kind): Info, bytes: &[u8]) -> Result<()> {
        let mut message = Message { key, size, kind, command: WRITE, ..Message::default() };
        let length = bytes.len().min(size as usize).min(32);
        message.bytes[..length].copy_from_slice(&bytes[..length]);
        self.call(&message).map(|_| ()).map_err(|(code, result)| {
            if code == NOT_PRIVILEGED {
                return Error::other("Administrator privileges are required to change fan speed.");
            }
            let key = String::from_utf8_lossy(&key.to_be_bytes()).into_owned();
            Error::other(format!("Couldn't write SMC key '{key}' (kr={code}, status={result})."))
        })
    }
}

pub(super) fn fan_control() -> Result<Box<dyn FanControl>> {
    Ok(Box::new(Smc::new(Connection::open()?)))
}

pub(super) fn missing_sensors() -> Option<&'static str> {
    Connection::open().is_err().then_some("AppleSMC is unavailable here. Virtual machines don't have one.")
}

// MARK: The computer

pub(super) fn uptime() -> f64 {
    let Some(boot) = sysctl::<libc::timeval>(c"kern.boottime") else { return 0.0 };
    (crate::sync::unix_now_f64() - boot.tv_sec as f64 - f64::from(boot.tv_usec) / 1e6).max(0.0)
}

pub(super) use unix::load;

pub(super) fn core_kinds() -> (usize, usize) {
    let count = |name| sysctl::<i32>(name).unwrap_or(0).max(0) as usize;
    (count(c"hw.perflevel0.logicalcpu"), count(c"hw.perflevel1.logicalcpu"))
}

pub(super) fn chip() -> Option<String> {
    let name = sysctl::<[u8; 128]>(c"machdep.cpu.brand_string")?;
    Some(String::from_utf8_lossy(&name).trim_end_matches('\0').to_owned())
}

// MARK: One process

pub(super) fn started(pid: u32) -> Option<u64> {
    let info = task(pid as i32)?;
    (info.pbsd.pbi_status != libc::SZOMB).then(|| started_at(&info.pbsd))
}

/// Apps are asked the way the Dock asks them, so they can offer to save.
pub(super) fn signal(pid: u32, started: u64, action: Action) -> Result<()> {
    if matches!(action, Action::Quit | Action::Force)
        && let Some(done) = end_app(pid as i32, action == Action::Force)
    {
        let refused = || Error::other("The app didn't accept being asked to quit.");
        return done.then_some(()).ok_or_else(refused);
    }
    unix::signal(pid, started, action)
}

/// None when the process isn't an app.
fn end_app(pid: i32, force: bool) -> Option<bool> {
    // Loaded only now: nothing else here needs AppKit.
    // SAFETY: a constant path; the library stays loaded.
    unsafe { libc::dlopen(c"/System/Library/Frameworks/AppKit.framework/AppKit".as_ptr(), libc::RTLD_LAZY) };
    let class = AnyClass::get(c"NSRunningApplication")?;
    // SAFETY: the methods' types are as declared by AppKit; the object is
    // used only within the pool.
    objc2::rc::autoreleasepool(|_| unsafe {
        let app: *mut AnyObject = msg_send![class, runningApplicationWithProcessIdentifier: pid];
        let app = app.as_ref()?;
        Some(if force { msg_send![app, forceTerminate] } else { msg_send![app, terminate] })
    })
}

pub(super) fn details(pid: u32) -> Details {
    let id = pid as i32;
    let mut buffer = Vec::new();
    sysctl_into(&mut [libc::CTL_KERN, libc::KERN_PROCARGS2, id], &mut buffer);
    // SAFETY: with no buffer, the call only says how much there is.
    let files = unsafe { libc::proc_pidinfo(id, libc::PROC_PIDLISTFDS, 0, null_mut(), 0) };
    let (numerator, denominator) = clock();
    let seconds = |ticks: u64| ticks as f64 * numerator as f64 / denominator as f64 / 1e9;
    let task = task(id).map(|t| t.ptinfo);
    Details {
        arguments: arguments(&buffer),
        open_files: (files > 0).then(|| files as usize / size_of::<libc::proc_fdinfo>()),
        user_seconds: task.as_ref().map(|t| seconds(t.pti_total_user)),
        system_seconds: task.as_ref().map(|t| seconds(t.pti_total_system)),
    }
}

/// How many there are, the program's path, padding, then the arguments and
/// after them the environment, which is nobody's business.
fn arguments(bytes: &[u8]) -> Vec<String> {
    let Some((count, rest)) = bytes.split_first_chunk::<4>() else { return Vec::new() };
    let path = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
    let padding = rest[path..].iter().take_while(|b| **b == 0).count();
    unix::arguments(&rest[path + padding..], i32::from_ne_bytes(*count).max(0) as usize)
}

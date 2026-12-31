//! FSEvents, the log macOS keeps on every volume.

use std::ffi::{CStr, c_char, c_void};
use std::sync::{Condvar, Mutex};
use std::time::Instant;

use core_foundation::array::CFArray;
use core_foundation::base::{TCFType, kCFAllocatorDefault};
use core_foundation::string::{CFString, CFStringRef};
use core_foundation_sys::array::CFArrayRef;
use core_foundation_sys::base::{CFAllocatorRef, CFRelease};
use core_foundation_sys::uuid::{CFUUIDCreateString, CFUUIDRef};

use super::{Accumulator, Outcome, Request, Timing};

type StreamRef = *mut c_void;
type Callback = extern "C" fn(*const c_void, *mut c_void, usize, *const *const c_char, *const u32, *const u64);

#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    retain: *const c_void,
    release: *const c_void,
    copy_description: *const c_void,
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn FSEventStreamCreate(
        allocator: CFAllocatorRef,
        callback: Callback,
        context: *const Context,
        paths: CFArrayRef,
        since: u64,
        latency: f64,
        flags: u32,
    ) -> StreamRef;
    fn FSEventStreamCreateRelativeToDevice(
        allocator: CFAllocatorRef,
        callback: Callback,
        context: *const Context,
        device: i32,
        paths: CFArrayRef,
        since: u64,
        latency: f64,
        flags: u32,
    ) -> StreamRef;
    fn FSEventStreamSetDispatchQueue(stream: StreamRef, queue: *mut c_void);
    fn FSEventStreamStart(stream: StreamRef) -> u8;
    fn FSEventStreamStop(stream: StreamRef);
    fn FSEventStreamInvalidate(stream: StreamRef);
    fn FSEventStreamRelease(stream: StreamRef);
    fn FSEventsGetCurrentEventId() -> u64;
    fn FSEventsCopyUUIDForDevice(device: i32) -> CFUUIDRef;
}

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attributes: *const c_void) -> *mut c_void;
    fn dispatch_release(object: *mut c_void);
    fn dispatch_sync_f(queue: *mut c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

const FLAG_NO_DEFER: u32 = 0x2;
const EVENT_MUST_SCAN_SUBDIRS: u32 = 0x01;
/// User dropped, kernel dropped, ids wrapped, root changed.
const EVENT_LOST: u32 = 0x02 | 0x04 | 0x08 | 0x20;
const EVENT_HISTORY_DONE: u32 = 0x10;

struct State<'a> {
    accumulator: Accumulator<'a>,
    lost: bool,
    stopped: bool,
    last_event: Option<Instant>,
}

struct Collector<'a> {
    state: Mutex<State<'a>>,
    done: Condvar,
    /// For device streams: the mount point their relative paths are under.
    mount: Option<&'a str>,
}

extern "C" fn received(
    _: *const c_void,
    info: *mut c_void,
    count: usize,
    paths: *const *const c_char,
    flags: *const u32,
    _: *const u64,
) {
    // SAFETY: `info` is the collector `replay` keeps alive until the queue
    // has drained; the two arrays hold `count` entries for this call.
    let (collector, paths, flags) = unsafe {
        (
            &*(info as *const Collector),
            std::slice::from_raw_parts(paths, count),
            std::slice::from_raw_parts(flags, count),
        )
    };
    let mut state = collector.state.lock().unwrap();
    if state.stopped {
        return;
    }
    state.last_event = Some(Instant::now());
    for (path, flag) in paths.iter().zip(flags) {
        if flag & EVENT_HISTORY_DONE != 0 {
            state.stopped = true;
            break;
        }
        state.lost |= flag & EVENT_LOST != 0;
        // SAFETY: a NUL-terminated string that lives as long as the call.
        let path = unsafe { CStr::from_ptr(*path) }.to_string_lossy();
        let recursive = flag & EVENT_MUST_SCAN_SUBDIRS != 0;
        match collector.mount {
            // A device stream names items relative to the volume.
            Some(mount) => {
                let relative = path.trim_start_matches('/');
                let full = if relative.is_empty() { mount.to_owned() } else { crate::paths::join(mount, relative) };
                state.accumulator.add(&full, recursive);
            }
            None => state.accumulator.add(&path, recursive),
        }
        // Nothing more can change the answer: stop reading.
        if state.lost || state.accumulator.is_full() {
            state.stopped = true;
            break;
        }
    }
    if state.stopped {
        collector.done.notify_all();
    }
}

extern "C" fn nothing(_: *mut c_void) {}

pub(super) fn replay(request: Request, timing: Timing, progress: &mut dyn FnMut(usize)) -> Outcome {
    let collector = Collector {
        state: Mutex::new(State { accumulator: request.accumulator, lost: false, stopped: false, last_event: None }),
        done: Condvar::new(),
        mount: request.device.map(|_| request.root),
    };
    let context = Context {
        version: 0,
        info: (&raw const collector) as *mut c_void,
        retain: std::ptr::null(),
        release: std::ptr::null(),
        copy_description: std::ptr::null(),
    };
    let watched = CFArray::from_CFTypes(&[CFString::new(if request.device.is_some() { "" } else { request.root })]);
    // SAFETY: `context` is copied; `collector` outlives the stream, which is
    // stopped and its queue drained before this function returns.
    unsafe {
        let stream = match request.device {
            Some(device) => FSEventStreamCreateRelativeToDevice(
                kCFAllocatorDefault,
                received,
                &context,
                device as i32,
                watched.as_concrete_TypeRef(),
                request.since,
                0.0,
                FLAG_NO_DEFER,
            ),
            None => FSEventStreamCreate(
                kCFAllocatorDefault,
                received,
                &context,
                watched.as_concrete_TypeRef(),
                request.since,
                0.0,
                FLAG_NO_DEFER,
            ),
        };
        if stream.is_null() {
            return Outcome::Unavailable;
        }
        let queue = dispatch_queue_create(c"ballast.changelog".as_ptr(), std::ptr::null());
        FSEventStreamSetDispatchQueue(stream, queue);
        let started = FSEventStreamStart(stream) != 0;
        if started {
            wait(&collector, timing, progress);
            FSEventStreamStop(stream);
        }
        FSEventStreamInvalidate(stream);
        FSEventStreamRelease(stream);
        dispatch_sync_f(queue, std::ptr::null_mut(), nothing); // drain any callback still running
        dispatch_release(queue);
        if !started {
            return Outcome::Unavailable;
        }
    }
    let state = collector.state.into_inner().unwrap();
    if state.lost {
        Outcome::HistoryLost
    } else if state.accumulator.is_full() {
        Outcome::TooMany(state.accumulator.len())
    } else if state.stopped {
        Outcome::Changes(state.accumulator.into_changes())
    } else {
        Outcome::TimedOut { events: state.accumulator.events() }
    }
}

fn wait(collector: &Collector, timing: Timing, progress: &mut dyn FnMut(usize)) {
    let start = Instant::now();
    let mut state = collector.state.lock().unwrap();
    while !state.stopped {
        let tick = std::time::Duration::from_millis(250);
        state = collector.done.wait_timeout(state, tick).unwrap().0;
        let (events, last) = (state.accumulator.events(), state.last_event);
        if state.stopped {
            break;
        }
        drop(state);
        progress(events);
        let elapsed = start.elapsed();
        let arriving = last.is_some_and(|at| at.elapsed() < timing.quiet);
        if elapsed >= timing.ceiling || (elapsed >= timing.timeout && !arriving) {
            return;
        }
        state = collector.state.lock().unwrap();
    }
}

pub(super) fn current_event() -> u64 {
    // SAFETY: takes nothing.
    unsafe { FSEventsGetCurrentEventId() }
}

pub(super) fn log_id(device: u64) -> Option<String> {
    // SAFETY: both results are ours to release; the string's wrapper does.
    unsafe {
        let uuid = FSEventsCopyUUIDForDevice(device as i32);
        if uuid.is_null() {
            return None;
        }
        let text: CFStringRef = CFUUIDCreateString(kCFAllocatorDefault, uuid);
        CFRelease(uuid.cast());
        (!text.is_null()).then(|| CFString::wrap_under_create_rule(text).to_string())
    }
}

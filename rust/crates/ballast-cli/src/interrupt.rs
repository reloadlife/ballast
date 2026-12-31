//! Waiting that Control-C ends early, so what's running can clean up first.

use std::time::Duration;

/// Takes over the signals that ask this process to end. Take one per run.
pub struct Interrupt(());

impl Interrupt {
    pub fn catch() -> Self {
        system::catch();
        Self(())
    }

    /// Sleeps, or returns true as soon as someone wants this to end.
    pub fn wait(&self, time: Duration) -> bool {
        system::wait(time)
    }
}

#[cfg(unix)]
mod system {
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::time::{Duration, Instant};

    /// A pipe: the handler writes to it, and the wait reads from it.
    static PIPE: [AtomicI32; 2] = [AtomicI32::new(-1), AtomicI32::new(-1)];

    extern "C" fn note(_signal: i32) {
        // SAFETY: `write` may be called from a signal handler.
        unsafe { libc::write(PIPE[1].load(Ordering::Relaxed), [1u8].as_ptr().cast(), 1) };
    }

    pub fn catch() {
        let mut ends = [-1; 2];
        // SAFETY: the array has room for both ends. The handler only writes
        // to the pipe, which stays open.
        unsafe {
            if libc::pipe(ends.as_mut_ptr()) != 0 {
                return;
            }
            for (slot, end) in PIPE.iter().zip(ends) {
                libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC);
                libc::fcntl(end, libc::F_SETFL, libc::O_NONBLOCK);
                slot.store(end, Ordering::Relaxed);
            }
            for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
                libc::signal(signal, note as extern "C" fn(i32) as libc::sighandler_t);
            }
        }
    }

    pub fn wait(time: Duration) -> bool {
        let end = Instant::now() + time;
        loop {
            // Rounded up: a wait of 0.4 ms mustn't become a busy loop.
            let left = end.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000);
            let mut pipe = libc::pollfd { fd: PIPE[0].load(Ordering::Relaxed), events: libc::POLLIN, revents: 0 };
            // SAFETY: one struct, as said.
            match unsafe { libc::poll(&mut pipe, 1, left.min(i32::MAX as u128) as i32) } {
                0 => return false,
                1.. => return true,
                // The signal itself ends the call; the pipe then says so.
                _ => {}
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    static ENDED: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }

    // Windows calls this on a thread of its own.
    unsafe extern "system" fn note(_event: u32) -> i32 {
        *ENDED.0.lock().unwrap() = true;
        ENDED.1.notify_all();
        1
    }

    pub fn catch() {
        // SAFETY: the handler lives as long as the program.
        unsafe { SetConsoleCtrlHandler(Some(note), 1) };
    }

    pub fn wait(time: Duration) -> bool {
        *ENDED.1.wait_timeout_while(ENDED.0.lock().unwrap(), time, |ended| !*ended).unwrap().0
    }
}

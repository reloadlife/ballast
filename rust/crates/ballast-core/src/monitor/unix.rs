//! What macOS and Linux do alike.

use std::ffi::CStr;
use std::time::Instant;

use super::Traffic;
use super::stop::Action;

pub(super) fn load() -> Option<[f64; 3]> {
    let mut load = [0.0; 3];
    // SAFETY: room for the three asked for.
    (unsafe { libc::getloadavg(load.as_mut_ptr(), 3) } == 3).then_some(load)
}

pub(super) fn signal(pid: u32, _started: u64, action: Action) -> crate::Result<()> {
    let signal = match action {
        Action::Quit => libc::SIGTERM,
        Action::Force => libc::SIGKILL,
        Action::Pause => libc::SIGSTOP,
        Action::Resume => libc::SIGCONT,
    };
    // SAFETY: plain numbers.
    if unsafe { libc::kill(pid as i32, signal) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error().into()) }
}

/// Zero-terminated strings, at most `limit` of them, 64 at the very most.
pub(super) fn arguments(bytes: &[u8], limit: usize) -> Vec<String> {
    let text = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    if text.is_empty() {
        return Vec::new();
    }
    text.split(|b| *b == 0).take(limit.min(64)).map(|a| String::from_utf8_lossy(a).into_owned()).collect()
}

/// Which address each interface has. They rarely change, so they're looked
/// up now and then only.
#[derive(Default)]
pub(super) struct Addresses {
    known: Vec<(String, String)>,
    at: Option<Instant>,
}

impl Addresses {
    /// Prefers the busiest interface with an address, and any with one over
    /// none.
    pub fn describe(&mut self, traffic: &mut Traffic) {
        if self.at.is_none_or(|at| at.elapsed().as_secs() >= 15) {
            self.known = addresses();
            self.at = Some(Instant::now());
        }
        let of = |name: &str| self.known.iter().find(|(n, _)| n == name);
        let busiest = of(&traffic.interface).or_else(|| traffic.others.iter().find_map(|n| of(n)));
        if let Some((name, address)) = busiest {
            (traffic.interface, traffic.address) = (name.clone(), Some(address.clone()));
        }
    }
}

/// IPv4, of what's up and leads out of this computer.
fn addresses() -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut list = std::ptr::null_mut();
    // SAFETY: the list is ours until it's freed, and an address is read as
    // IPv4 only where it says it is.
    unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return found;
        }
        let mut at = list;
        while let Some(entry) = at.as_ref() {
            at = entry.ifa_next;
            let flags = entry.ifa_flags as i32;
            let is_ready =
                flags & libc::IFF_UP != 0 && flags & libc::IFF_RUNNING != 0 && flags & libc::IFF_LOOPBACK == 0;
            if !is_ready || entry.ifa_addr.is_null() || i32::from((*entry.ifa_addr).sa_family) != libc::AF_INET {
                continue;
            }
            let address = entry.ifa_addr.cast::<libc::sockaddr_in>().read_unaligned().sin_addr.s_addr;
            let name = CStr::from_ptr(entry.ifa_name).to_string_lossy().into_owned();
            found.push((name, std::net::Ipv4Addr::from(address.to_ne_bytes()).to_string()));
        }
        libc::freeifaddrs(list);
    }
    found
}

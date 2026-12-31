//! The text the Linux kernel answers in under /proc. No system calls here,
//! so it's tested everywhere.

use super::math::Ticks;
use super::snapshot::{Memory, Pressure};

fn numbers(text: &str) -> impl Iterator<Item = u64> {
    text.split_ascii_whitespace().map_while(|n| n.parse().ok())
}

/// /proc/stat: a line for each core that's on.
pub fn cores(text: &str, cores: &mut Vec<Ticks>) {
    cores.clear();
    // The first line is all of them together; those after are other counters.
    for line in text.lines().skip(1).take_while(|l| l.starts_with("cpu")) {
        let mut at = [0u64; 8];
        for (slot, value) in at.iter_mut().zip(numbers(line.split_once(' ').map_or("", |l| l.1))) {
            *slot = value;
        }
        let [user, nice, system, idle, waiting, interrupts, soft, stolen] = at;
        // Cut to 32 bits: only differences count, and those wrap.
        cores.push(Ticks {
            user: user as u32,
            nice: nice as u32,
            system: (system + interrupts + soft + stolen) as u32,
            idle: (idle + waiting) as u32,
        });
    }
}

/// /proc/meminfo.
pub fn memory(text: &str) -> Memory {
    let mut memory = Memory::default();
    let (mut available, mut buffers, mut cached, mut shared, mut reclaimable) = (0, 0, 0, 0, 0);
    let mut swap_free = 0;
    for (name, value) in text.lines().filter_map(|l| l.split_once(':')) {
        let bytes = numbers(value).next().unwrap_or(0) << 10;
        match name {
            "MemTotal" => memory.total = bytes,
            "MemAvailable" => available = bytes,
            "Buffers" => buffers = bytes,
            "Cached" => cached = bytes,
            "Shmem" => shared = bytes,
            "SReclaimable" => reclaimable = bytes,
            "AnonPages" => memory.app = bytes,
            "SUnreclaim" | "KernelStack" | "PageTables" | "Percpu" => memory.wired += bytes,
            "Zswap" => memory.compressed = bytes,
            "SwapTotal" => memory.swap_total = bytes,
            "SwapFree" => swap_free = bytes,
            _ => {}
        }
    }
    // Files in shared memory are counted as cached, but can't be dropped.
    memory.app += shared;
    memory.cached = (buffers + cached + reclaimable).saturating_sub(shared);
    memory.used = memory.total.saturating_sub(available);
    memory.swap_used = memory.swap_total.saturating_sub(swap_free);
    memory
}

/// How much time was lost waiting for memory, from /proc/pressure/memory.
/// Kernels without it leave only how much is still available.
pub fn pressure(stalls: Option<&str>, memory: &Memory) -> Pressure {
    let average = |kind: &str| {
        let line = stalls?.lines().find_map(|l| l.strip_prefix(kind))?;
        line.split_ascii_whitespace().find_map(|f| f.strip_prefix("avg10="))?.parse::<f64>().ok()
    };
    match (average("some"), average("full")) {
        // A tenth of the last ten seconds with nothing running at all.
        (_, Some(full)) if full >= 10.0 => Pressure::Critical,
        (Some(some), _) if some >= 10.0 => Pressure::Warning,
        (Some(_), _) => Pressure::Normal,
        _ if memory.total == 0 => Pressure::Normal,
        _ => match 1.0 - memory.used_share() {
            left if left < 0.04 => Pressure::Critical,
            left if left < 0.10 => Pressure::Warning,
            _ => Pressure::Normal,
        },
    }
}

/// /proc/net/dev: the interfaces that lead out of this computer, with the
/// bytes received and sent.
pub fn interfaces(text: &str) -> impl Iterator<Item = (&str, u64, u64)> {
    text.lines().skip(2).filter_map(|line| {
        let (name, counters) = line.split_once(':')?;
        let name = name.trim();
        let mut counters = numbers(counters);
        let received = counters.next()?;
        leads_out(name).then_some((name, received, counters.nth(7)?))
    })
}

/// Tunnels, bridges and containers' links carry what a real one carries
/// again.
fn leads_out(name: &str) -> bool {
    const INSIDE: [&str; 17] = [
        "lo",
        "veth",
        "docker",
        "br-",
        "virbr",
        "vnet",
        "tun",
        "tap",
        "wg",
        "tailscale",
        "ifb",
        "dummy",
        "cni",
        "flannel",
        "cali",
        "lxc",
        "podman",
    ];
    // "lo" is a whole name; Wi-Fi may be "lo…something" only in theory.
    !INSIDE.iter().any(|i| name.strip_prefix(i).is_some_and(|rest| *i != "lo" || rest.is_empty()))
}

/// /proc/diskstats: whole disks with the bytes read and written.
pub fn disks(text: &str) -> impl Iterator<Item = (&str, u64, u64)> {
    const SECTOR: u64 = 512;
    text.lines().filter_map(|line| {
        let mut fields = line.split_ascii_whitespace().skip(2);
        let name = fields.next()?;
        let mut fields = fields.map(|f| f.parse::<u64>().unwrap_or(0));
        let read = fields.nth(2)?;
        is_whole_disk(name).then_some((name, read * SECTOR, fields.nth(3)? * SECTOR))
    })
}

/// Partitions, and the devices made out of disks (LVM, RAID, encryption),
/// would count everything twice.
fn is_whole_disk(name: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if let Some(rest) = name.strip_prefix("nvme").or_else(|| name.strip_prefix("mmcblk")) {
        // "nvme0n1", "mmcblk0"; their partitions end in "p1", and
        // "nvme0c0n1" is one path to a disk that's listed already.
        return rest.split('n').all(digits);
    }
    ["sd", "vd", "hd", "xvd"]
        .iter()
        .filter_map(|kind| name.strip_prefix(kind))
        .any(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_lowercase()))
}

/// /proc/<pid>/stat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat<'a> {
    /// At most 15 characters.
    pub name: &'a str,
    pub state: u8,
    pub parent: u32,
    pub is_kernel: bool,
    pub user: u64,
    pub system: u64,
    pub threads: u32,
    /// Ticks since the computer started.
    pub started: u64,
    pub resident_pages: u64,
}

pub fn stat(text: &str) -> Option<Stat<'_>> {
    const KERNEL_THREAD: u64 = 0x0020_0000;
    // A name may hold spaces and brackets.
    let (start, rest) = text.rsplit_once(") ")?;
    let name = start.split_once('(')?.1;
    let mut fields = rest.split_ascii_whitespace();
    let state = *fields.next()?.as_bytes().first()?;
    let mut fields = fields.map(|f| f.parse::<u64>().unwrap_or(0));
    let parent = fields.next()? as u32;
    let is_kernel = fields.nth(4)? & KERNEL_THREAD != 0;
    let (user, system) = (fields.nth(4)?, fields.next()?);
    let threads = fields.nth(4)? as u32;
    let started = fields.nth(1)?;
    let resident_pages = fields.nth(1)?;
    Some(Stat { name, state, parent, is_kernel, user, system, threads, started, resident_pages })
}

/// /proc/<pid>/statm: pages that are the process's own. Shared ones would
/// count again for every process of a browser.
pub fn private_pages(text: &str) -> Option<u64> {
    let mut fields = numbers(text).skip(1);
    Some(fields.next()?.saturating_sub(fields.next()?))
}

/// "0-7,12" → 9.
pub fn cpu_list(text: &str) -> usize {
    let count = |part: &str| {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        Some((last.parse::<usize>().ok()? + 1).saturating_sub(first.parse().ok()?))
    };
    text.trim().split(',').filter_map(count).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_cores() {
        let text = "cpu  300 0 150 1550 0 0 0 0 0 0\n\
            cpu0 100 5 50 850 10 1 2 3 0 0\ncpu1 200 0 100 700 0 0 0 0 0 0\nintr 12345 0 9\nctxt 1\n";
        let mut found = Vec::new();
        cores(text, &mut found);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], Ticks { user: 100, nice: 5, system: 56, idle: 860 });
    }

    const MEMINFO: &str = "MemTotal:       16000000 kB\nMemFree:         2000000 kB\nMemAvailable:    6000000 kB\n\
        Buffers:          100000 kB\nCached:          4000000 kB\nSwapCached:            0 kB\nShmem:            500000 kB\n\
        AnonPages:       7000000 kB\nZswap:             50000 kB\nSReclaimable:     400000 kB\nSUnreclaim:       200000 kB\n\
        KernelStack:       20000 kB\nPageTables:        80000 kB\nSwapTotal:       8000000 kB\nSwapFree:        7000000 kB\n\
        HugePages_Total:       0\n";

    #[test]
    fn reads_memory() {
        let memory = memory(MEMINFO);
        let mb = |kb: u64| kb << 10;
        assert_eq!((memory.total, memory.used), (mb(16_000_000), mb(10_000_000)));
        assert_eq!((memory.app, memory.wired, memory.compressed), (mb(7_500_000), mb(300_000), mb(50_000)));
        assert_eq!((memory.cached, memory.swap_used), (mb(4_000_000), mb(1_000_000)));
        assert_eq!(memory.percent(), 63);
    }

    #[test]
    fn pressure_is_time_lost_not_memory_used() {
        let text = |some: &str, full: &str| {
            format!(
                "some avg10={some} avg60=0.00 avg300=0.00 total=1\nfull avg10={full} avg60=0.00 avg300=0.00 total=1\n"
            )
        };
        let full = Memory { total: 100, used: 98, ..Memory::default() };
        for (some, stalled, expected) in [
            ("0.00", "0.00", Pressure::Normal),
            ("12.50", "3.00", Pressure::Warning),
            ("40.00", "25.00", Pressure::Critical),
        ] {
            assert_eq!(pressure(Some(&text(some, stalled)), &full), expected);
        }
        assert_eq!(pressure(None, &full), Pressure::Critical);
        assert_eq!(pressure(None, &Memory { used: 93, ..full }), Pressure::Warning);
        assert_eq!(pressure(None, &Memory { used: 50, ..full }), Pressure::Normal);
        assert_eq!(pressure(None, &Memory::default()), Pressure::Normal);
    }

    #[test]
    fn reads_the_network() {
        let text = "Inter-|   Receive                                                |  Transmit\n \
            face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    \
            lo: 100 1 0 0 0 0 0 0 100 1 0 0 0 0 0 0\n\
            docker0: 5 1 0 0 0 0 0 0 5 1 0 0 0 0 0 0\n  \
            wlp2s0: 80948311    7332    0    0    0     0          0         0  1645438    3689    0    0    0     0       0          0\n";
        assert_eq!(interfaces(text).collect::<Vec<_>>(), [("wlp2s0", 80_948_311, 1_645_438)]);
    }

    #[test]
    fn counts_every_disk_once() {
        let text = " 259 0 nvme0n1 10 0 2000 5 20 0 4000 9 0 1 1 0 0 0 0 0 0\n 259 1 nvme0n1p1 1 0 8 0 0 0 0 0 0 0 0\n   \
            8 0 sda 1 0 10 0 1 0 20 0 0 0 0\n   8 1 sda1 1 0 10 0 1 0 20 0 0 0 0\n 253 0 dm-0 1 0 9 0 1 0 9 0 0 0 0\n   \
            7 0 loop0 1 0 9 0 0 0 0 0 0 0 0\n 252 0 zram0 1 0 9 0 0 0 0 0 0 0 0\n 179 0 mmcblk0 1 0 2 0 1 0 4 0 0 0 0\n";
        let expected = [("nvme0n1", 2000 * 512, 4000 * 512), ("sda", 5120, 10_240), ("mmcblk0", 1024, 2048)];
        assert_eq!(disks(text).collect::<Vec<_>>(), expected);
        assert!(!is_whole_disk("nvme0c0n1") && !is_whole_disk("mmcblk0p2") && !is_whole_disk("mmcblk0boot0"));
    }

    #[test]
    fn reads_processes_whatever_they_are_called() {
        let text = "4321 (a) (b c) S 77 4321 4321 0 -1 4194560 100 0 0 0 150 50 0 0 20 0 9 0 555 1000000 2500 18446744073709551615 1 1 0 0 0 0 0";
        let found = stat(text).unwrap();
        let expected = Stat {
            name: "a) (b c",
            state: b'S',
            parent: 77,
            is_kernel: false,
            user: 150,
            system: 50,
            threads: 9,
            started: 555,
            resident_pages: 2500,
        };
        assert_eq!(found, expected);
        assert!(stat("2 (kthreadd) S 0 0 0 0 -1 2129984 0 0 0 0 0 0 0 0 20 0 1 0 9 0 0 1").unwrap().is_kernel);
        assert_eq!((stat(""), stat("1 (x")), (None, None));
        assert_eq!(private_pages("5000 2500 700 1 0 900 0"), Some(1800));
        assert_eq!((cpu_list("0-7,12\n"), cpu_list("3"), cpu_list("")), (9, 1, 0));
    }
}

//! Measures every folder under a path, like `du -x`.
//!
//! Resource use is part of the contract, not a tuning detail:
//! - **Disk:** a spinning disk is read by one thread, since parallel reads
//!   make its head seek. Reading a folder doesn't update its access time
//!   where the system lets us say so, so a scan writes nothing.
//! - **CPU:** threads are capped (see [`Threads`]), small walks start none.
//! - **Memory:** one 24-byte record and the name per folder, and 16 bytes for
//!   each name of a hard-linked file. Other files are counted and dropped;
//!   only large ones are kept.
//!
//! The result doesn't depend on which thread got where first: folders are
//! numbered in path order, and a hard-linked file counts in the first folder
//! in that order that names it.

mod links;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as system;
#[cfg(windows)]
use windows as system;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use rayon::slice::ParallelSliceMut;
use serde::{Deserialize, Serialize};

pub use links::HardLinks;

use crate::exclusions::Exclusions;
use crate::files::{LARGE_FILE_THRESHOLD, WalkFile};
use crate::pages::{Pages, Table};
use crate::sharing::Identity;
use crate::sync::{Throttle, unix_now};
use crate::{Error, Result, paths, platform};

/// One folder's measurements. Files are folded into their folder's `own`
/// bytes, and only the large ones are also listed in `large`.
///
/// Field names in files match the Swift app's `WalkNode`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalkNode {
    /// Walk-local id: 0 is the walk root, others count up in path order.
    pub local: i64,
    /// Walk-local parent id, -1 for the walk root.
    pub parent: i64,
    /// The folder's name; the walked path itself for the root.
    pub name: String,
    pub own: i64,
    #[serde(rename = "ownFiles")]
    pub own_files: i64,
    pub total: i64,
    pub files: i64,
    /// errno when the folder could not be read (EACCES: permissions,
    /// EPERM: macOS privacy protection).
    pub err: i32,
    /// Newest modification time (Unix seconds) of anything in the subtree.
    pub newest: i64,
    /// Files directly in this folder of at least the large-file threshold,
    /// each still counted in `own`.
    #[serde(default)]
    pub large: Vec<WalkFile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WalkProgress {
    pub dirs: u64,
    pub files: u64,
    pub bytes: i64,
    pub path: String,
}

/// How many threads list folders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Threads {
    /// One on a spinning disk; otherwise half the cores, from 2 to 8.
    #[default]
    Auto,
    Exactly(usize),
}

impl Threads {
    fn resolve(self, path: &str) -> usize {
        match self {
            Self::Exactly(count) => count.clamp(1, 64),
            Self::Auto if platform::is_rotational(path) == Some(true) => 1,
            Self::Auto => std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 8)),
        }
    }
}

pub struct WalkOptions<'a> {
    /// Folders left out entirely, as full paths below the walked one.
    pub skip: &'a Exclusions,
    /// Files of at least this many allocated bytes are listed.
    pub large_files: i64,
    pub threads: Threads,
    pub cancelled: &'a (dyn Fn() -> bool + Sync),
    pub progress: &'a (dyn Fn(WalkProgress) + Sync),
    /// Carries counted hard links across walks.
    pub links: Option<&'a HardLinks>,
    /// Set when something is dated more than a day ahead, so that `newest`
    /// can't be trusted.
    pub odd_dates: Option<&'a AtomicBool>,
    /// Other devices the walk may enter: on Linux, a home folder that is its
    /// own partition is still part of "this computer".
    pub also: &'a [u64],
}

static NOTHING_SKIPPED: OnceLock<Exclusions> = OnceLock::new();

impl Default for WalkOptions<'_> {
    fn default() -> Self {
        Self {
            skip: NOTHING_SKIPPED.get_or_init(Exclusions::default),
            large_files: LARGE_FILE_THRESHOLD,
            threads: Threads::Auto,
            cancelled: &|| false,
            progress: &|_| {},
            links: None,
            odd_dates: None,
            also: &[],
        }
    }
}

/// Modification times more than a day ahead are bogus (clock skew, broken
/// archives) and would make every folder above look "modified in the future".
pub fn plausible(time: i64) -> i64 {
    if time <= unix_now() + 86_400 { time } else { 0 }
}

// MARK: What the systems report

/// What a listing says about one entry of a folder.
pub(crate) struct Entry<'a> {
    /// The name as text; U+FFFD stands in for what isn't valid Unicode.
    pub name: &'a str,
    pub kind: EntryKind<'a>,
}

pub(crate) enum EntryKind<'a> {
    /// A folder on this walk's volume.
    Folder {
        /// The name as the system has it, to open it with.
        native: &'a std::ffi::OsStr,
        /// Allocated bytes and modification time, when the listing had them.
        meta: Option<(i64, i64)>,
    },
    File {
        bytes: i64,
        size: i64,
        modified: i64,
        /// Set for regular files that may have other names.
        link: Option<(u64, u64)>,
        inode: u64,
        /// Not a link, socket or device.
        regular: bool,
    },
}

// MARK: Records

/// A folder while walking. 24 bytes; its name is in its block's `names`, and
/// its id says which block and where in it.
struct Record {
    own: i64,
    parent: u32,
    files: u32,
    /// Unix seconds. [`plausible`] keeps the future out, so they fit.
    newest: u32,
    /// Where the name starts. It ends where the next folder's does.
    name_at: u32,
}

impl Record {
    fn saw(&mut self, modified: i64) {
        self.newest = self.newest.max(seconds(modified));
    }
}

/// As far as 2106. Earlier than 1970 is as good as never.
fn seconds(time: i64) -> u32 {
    time.clamp(0, u32::MAX as i64) as u32
}

/// Folders one thread found one after another. Blocks stay where they were
/// filled: a table that grows, or is put together from several, is in memory
/// twice while it's copied.
struct Block {
    names: Table<u8>,
    records: Table<Record>,
    /// The few that couldn't be read, by place, and why.
    errors: Vec<(u32, i32)>,
}

impl Default for Block {
    fn default() -> Self {
        Self { names: Table::new_in(Pages), records: Table::new_in(Pages), errors: Vec::new() }
    }
}

impl Block {
    /// As bytes, which sort like the text they are.
    fn name(&self, place: usize) -> &[u8] {
        let end = self.records.get(place + 1).map_or(self.names.len(), |next| next.name_at as usize);
        &self.names[self.records[place].name_at as usize..end]
    }
    fn error(&self, place: usize) -> i32 {
        self.errors.binary_search_by_key(&(place as u32), |e| e.0).map_or(0, |at| self.errors[at].1)
    }
}

/// Folders in a block. An id is the block's number times this, plus the
/// folder's place in it.
const BLOCK: usize = 4096;

/// Every folder found, by id.
struct Folders(Vec<Block>);

impl Folders {
    fn get(&self, id: u32) -> &Record {
        &self.0[id as usize / BLOCK].records[id as usize % BLOCK]
    }
    fn get_mut(&mut self, id: u32) -> &mut Record {
        &mut self.0[id as usize / BLOCK].records[id as usize % BLOCK]
    }
    fn name(&self, id: u32) -> &[u8] {
        self.0[id as usize / BLOCK].name(id as usize % BLOCK)
    }
    fn error(&self, id: u32) -> i32 {
        self.0[id as usize / BLOCK].error(id as usize % BLOCK)
    }
    fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.iter().enumerate().flat_map(|(at, block)| (0..block.records.len()).map(move |i| (at * BLOCK + i) as u32))
    }
}

/// One name of a file that has several. A disk can hold more of these than
/// folders, so this is all that's kept: the first folder in path order that
/// names a file is the one it counts in, and [`LinkRun`] says the folder.
struct Link {
    inode: u64,
    /// Allocated, in units of [`UNIT`].
    units: u32,
    modified: u32,
}

/// What file systems count allocated space in.
const UNIT: i64 = 512;

/// The linked names one folder has, one after another in `Links`.
struct LinkRun {
    dir: u32,
    start: u32,
    len: u16,
    /// Which of the thread's `devices`.
    device: u16,
}

/// Linked names one thread found. In pieces, for the same reason as [`Block`].
struct Links {
    pieces: Vec<Table<Link>>,
    runs: Table<LinkRun>,
    devices: Vec<u64>,
}

impl Default for Links {
    fn default() -> Self {
        Self { pieces: Vec::new(), runs: Table::new_in(Pages), devices: Vec::new() }
    }
}

impl Links {
    fn push(&mut self, dir: u32, device: u64, link: Link) {
        if self.pieces.last().is_none_or(|piece| piece.len() == BLOCK) {
            self.pieces.push(Table::new_in(Pages));
        }
        let start = ((self.pieces.len() - 1) * BLOCK + self.pieces[self.pieces.len() - 1].len()) as u32;
        self.pieces.last_mut().expect("just made").push(link);
        match self.runs.last_mut() {
            Some(run) if run.dir == dir && self.devices[run.device as usize] == device && run.len < u16::MAX => {
                run.len += 1;
            }
            _ => {
                let known = self.devices.iter().position(|d| *d == device);
                let at = known.unwrap_or_else(|| {
                    self.devices.push(device);
                    self.devices.len() - 1
                });
                self.runs.push(LinkRun { dir, start, len: 1, device: at as u16 });
            }
        }
    }

    fn of(&self, run: &LinkRun) -> impl Iterator<Item = &Link> {
        (run.start as usize..run.start as usize + run.len as usize).map(|at| &self.pieces[at / BLOCK][at % BLOCK])
    }
}

/// A name of a linked file that is listed by name, or whose size [`Link`] has
/// no room for.
struct LargeLink {
    device: u64,
    dir: u32,
    file: WalkFile,
}

/// What one thread found.
#[derive(Default)]
struct Shard {
    /// The number of the block being filled, and the block.
    filling: Option<(u32, Block)>,
    full: Vec<(u32, Block)>,
    links: Links,
    large_links: Vec<LargeLink>,
    large: Vec<(u32, WalkFile)>,
}

impl Shard {
    /// The block with room for one more folder.
    fn block(&mut self, next: &AtomicU32) -> &mut (u32, Block) {
        if self.filling.as_ref().is_some_and(|(_, block)| block.records.len() == BLOCK) {
            let (number, mut block) = self.filling.take().expect("just looked");
            block.names.shrink_to_fit();
            self.full.push((number, block));
        }
        self.filling.get_or_insert_with(|| (next.fetch_add(1, Ordering::Relaxed), Block::default()))
    }
}

const NO_PARENT: u32 = u32::MAX;

struct Pending {
    path: PathBuf,
    parent: u32,
    meta: Option<(i64, i64)>,
}

struct Walk<'a> {
    options: &'a WalkOptions<'a>,
    device: u64,
    links: &'a HardLinks,
    /// What the calling thread found, before any other joined in.
    own: Mutex<Shard>,
    /// One for each pool thread.
    shards: OnceLock<Vec<Mutex<Shard>>>,
    /// The next block's number.
    next: AtomicU32,
    dirs: AtomicU64,
    files: AtomicU64,
    bytes: AtomicI64,
    ticks: AtomicUsize,
    throttle: Throttle,
    stop: AtomicBool,
}

impl<'a> Walk<'a> {
    fn new(options: &'a WalkOptions<'a>, device: u64, links: &'a HardLinks) -> Self {
        Self {
            options,
            device,
            links,
            own: Mutex::default(),
            shards: OnceLock::new(),
            next: AtomicU32::new(0),
            dirs: AtomicU64::new(0),
            files: AtomicU64::new(0),
            bytes: AtomicI64::new(0),
            ticks: AtomicUsize::new(0),
            throttle: Throttle::default(),
            stop: AtomicBool::new(false),
        }
    }

    fn should_stop(&self) -> bool {
        if self.stop.load(Ordering::Relaxed) {
            return true;
        }
        // Callers' checks can be system calls: ask every 32 folders.
        if self.ticks.fetch_add(1, Ordering::Relaxed) & 31 == 0 && (self.options.cancelled)() {
            self.stop.store(true, Ordering::Relaxed);
            return true;
        }
        false
    }

    /// Lists one folder and hands its subfolders to `found`.
    fn list(&self, shard: &Mutex<Shard>, folder: Pending, buffer: &mut system::Buffer, found: &mut dyn FnMut(Pending)) {
        if self.should_stop() {
            return;
        }
        let mut shard = shard.lock().unwrap();
        let (number, block) = shard.block(&self.next);
        let id = *number * BLOCK as u32 + block.records.len() as u32;
        let name = folder.path.file_name().unwrap_or(folder.path.as_os_str()).to_string_lossy();
        let name_at = block.names.len() as u32;
        block.names.extend_from_slice(name.as_bytes());
        let mut record = Record { own: 0, parent: folder.parent, files: 0, newest: 0, name_at };
        let (mut files, mut bytes) = (0u64, 0i64);
        let options = self.options;

        let outcome = system::list(&folder.path, folder.meta, self, buffer, &mut |entry| match entry.kind {
            EntryKind::Folder { native, meta } => {
                let path = folder.path.join(native);
                if !options.skip.is_empty() && paths::from_native(&path).is_some_and(|p| options.skip.contains(&p)) {
                    return;
                }
                found(Pending { path, parent: id, meta });
            }
            EntryKind::File { bytes: allocated, size, modified, link, inode, regular } => {
                files += 1;
                bytes += allocated;
                let modified = self.plausible(modified);
                if let Some((device, inode)) = link {
                    if cfg!(windows) {
                        // NTFS doesn't say which files have several names, so
                        // every one is checked, and the first seen counts.
                        if !self.links.insert(device, inode) {
                            return;
                        }
                    } else {
                        let units = u32::try_from(allocated / UNIT).ok().filter(|_| allocated % UNIT == 0);
                        match units {
                            Some(units) if allocated < options.large_files => {
                                shard.links.push(id, device, Link { inode, units, modified: seconds(modified) });
                            }
                            _ => {
                                let name = entry.name.to_owned();
                                let file = WalkFile { name, bytes: allocated, size, modified, inode };
                                shard.large_links.push(LargeLink { device, dir: id, file });
                            }
                        }
                        return;
                    }
                }
                record.own += allocated;
                record.files += 1;
                record.saw(modified);
                if regular && allocated >= options.large_files {
                    let file = WalkFile { name: entry.name.to_owned(), bytes: allocated, size, modified, inode };
                    shard.large.push((id, file));
                }
            }
        });
        let (own, modified) = outcome.meta;
        record.own += own;
        record.saw(self.plausible(modified));
        let (_, block) = shard.filling.as_mut().expect("this folder is in it");
        if outcome.err != 0 {
            block.errors.push((block.records.len() as u32, outcome.err));
        }
        block.records.push(record);
        drop(shard);

        let dirs = self.dirs.fetch_add(1, Ordering::Relaxed) + 1;
        let files = self.files.fetch_add(files, Ordering::Relaxed) + files;
        let bytes = self.bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;
        if self.throttle.ready() {
            (options.progress)(WalkProgress { dirs, files, bytes, path: folder.path.to_string_lossy().into_owned() });
        }
    }

    fn plausible(&self, time: i64) -> i64 {
        let kept = plausible(time);
        if kept != time
            && let Some(odd) = self.options.odd_dates
        {
            odd.store(true, Ordering::Relaxed);
        }
        kept
    }

    fn spawn<'s>(&'s self, scope: &rayon::Scope<'s>, folder: Pending) {
        scope.spawn(move |scope| {
            let thread = rayon::current_thread_index().unwrap_or(0);
            let shard = &self.shards.get().expect("set before spawning")[thread];
            system::with_buffer(|buffer| {
                self.list(shard, folder, buffer, &mut |found| self.spawn(scope, found));
            });
        });
    }
}

/// Threads are kept between walks: an update makes many small ones.
fn pool(threads: usize) -> Result<Arc<rayon::ThreadPool>> {
    static POOLS: Mutex<Vec<(usize, Arc<rayon::ThreadPool>)>> = Mutex::new(Vec::new());
    let mut pools = POOLS.lock().unwrap();
    if let Some((_, pool)) = pools.iter().find(|(count, _)| *count == threads) {
        return Ok(pool.clone());
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("ballast-walk-{i}"))
        // Per thread, so every one that lists folders has to ask for it.
        .start_handler(|_| platform::leave_cloud_files_in_the_cloud())
        .build()
        .map_err(|e| Error::other(format!("couldn't start scan threads: {e}")))?;
    let pool = Arc::new(pool);
    pools.push((threads, pool.clone()));
    Ok(pool)
}

/// Folders found but not yet listed before other threads join in. Most
/// updates never get there.
const PARALLEL_FROM: usize = 24;

/// Measures everything under `path` on its own volume. `emit` gets one node
/// per folder, the root first and every folder before the ones inside it,
/// with final totals.
///
/// A path that can't be opened gives one node with its error. A path that
/// isn't a folder gives none; see [`measure`] for one that may be a file.
pub fn walk(path: &str, options: &WalkOptions, mut emit: impl FnMut(WalkNode) -> Result<()>) -> Result<()> {
    let _cloud = platform::CloudFilesStay::on_this_thread();
    let native = paths::native(path);
    let root = match system::root(&native) {
        Ok(Some(root)) => root,
        Ok(None) => return Ok(()),
        Err(err) => {
            return emit(WalkNode {
                local: 0,
                parent: -1,
                name: path.to_owned(),
                own: 0,
                own_files: 0,
                total: 0,
                files: 0,
                err,
                newest: 0,
                large: Vec::new(),
            });
        }
    };
    let own_links;
    let links = match options.links {
        Some(links) => links,
        None => {
            own_links = HardLinks::default();
            &own_links
        }
    };
    let walk = Walk::new(options, root.device, links);

    let mut pending = vec![Pending { path: native, parent: NO_PARENT, meta: Some(root.meta) }];
    let mut threads = None;
    system::with_buffer(|buffer| {
        while let Some(folder) = pending.pop() {
            walk.list(&walk.own, folder, buffer, &mut |f| pending.push(f));
            if pending.len() >= PARALLEL_FROM && *threads.get_or_insert_with(|| options.threads.resolve(path)) > 1 {
                break;
            }
        }
    });
    if let (Some(threads), false) = (threads, pending.is_empty()) {
        let _ = walk.shards.set((0..threads).map(|_| Mutex::default()).collect());
        pool(threads)?.in_place_scope(|scope| {
            for folder in pending.drain(..) {
                walk.spawn(scope, folder);
            }
        });
    }
    if walk.stop.load(Ordering::Relaxed) || (options.cancelled)() {
        return Err(Error::Cancelled);
    }
    (options.progress)(WalkProgress {
        dirs: walk.dirs.load(Ordering::Relaxed),
        files: walk.files.load(Ordering::Relaxed),
        bytes: walk.bytes.load(Ordering::Relaxed),
        path: path.to_owned(),
    });
    let shards = std::iter::once(walk.own)
        .chain(walk.shards.into_inner().unwrap_or_default())
        .map(|s| s.into_inner().unwrap())
        .collect();
    assemble(path, shards, links, options.large_files, &mut emit)
}

/// Puts what the threads found in path order, settles hard links, adds up
/// the totals and emits every folder.
fn assemble(
    path: &str,
    shards: Vec<Shard>,
    links: &HardLinks,
    large_files: i64,
    emit: &mut dyn FnMut(WalkNode) -> Result<()>,
) -> Result<()> {
    let mut blocks: Vec<(u32, Block)> = Vec::new();
    let mut links_found: Vec<Links> = Vec::new();
    let mut large_links: Vec<LargeLink> = Vec::new();
    let mut large: Vec<(u32, WalkFile)> = Vec::new();
    for mut shard in shards {
        blocks.append(&mut shard.full);
        blocks.extend(shard.filling);
        links_found.push(shard.links);
        large_links.append(&mut shard.large_links);
        large.append(&mut shard.large);
    }
    // Every number was handed out once, and its block kept.
    blocks.sort_unstable_by_key(|(number, _)| *number);
    let mut folders = Folders(blocks.into_iter().map(|(_, block)| block).collect());
    // Ids go up to here; the last block of each thread leaves a gap.
    let ids = folders.0.len() * BLOCK;

    // Folders by parent, then by name.
    let mut order: Table<u32> = Table::new_in(Pages);
    order.extend(folders.ids());
    if order.is_empty() {
        return Err(Error::Cancelled);
    }
    let by_name = |a: &u32, b: &u32| {
        // NO_PARENT + 1 wraps to 0: the root sorts first.
        let parent = |id: u32| folders.get(id).parent.wrapping_add(1);
        parent(*a).cmp(&parent(*b)).then_with(|| (folders.name(*a), *a).cmp(&(folders.name(*b), *b)))
    };
    if order.len() > 20_000 {
        pool(2)?.install(|| order.par_sort_unstable_by(by_name));
    } else {
        order.sort_unstable_by(by_name);
    }
    // Where each folder's subfolders start in `order`; once a folder has its
    // place in `sequence`, that instead.
    let mut local: Table<u32> = Table::new_in(Pages);
    local.resize(ids, u32::MAX);
    for (at, &id) in order.iter().enumerate() {
        let parent = folders.get(id).parent;
        if parent != NO_PARENT && local[parent as usize] == u32::MAX {
            local[parent as usize] = at as u32;
        }
    }

    // Path order: `sequence[local] = id`, `local[id]` the other way.
    let mut sequence: Table<u32> = Table::with_capacity_in(order.len(), Pages);
    let mut stack = vec![order[0]];
    while let Some(id) = stack.pop() {
        let start = std::mem::replace(&mut local[id as usize], sequence.len() as u32);
        sequence.push(id);
        if start != u32::MAX {
            let mark = stack.len();
            stack.extend(order[start as usize..].iter().take_while(|c| folders.get(**c).parent == id));
            stack[mark..].reverse();
        }
    }
    drop(order);

    // Each hard-linked file counts once, in the first folder that names it:
    // the folders with such names in path order, whichever thread had them.
    for found in &mut links_found {
        found.runs.sort_unstable_by_key(|run| local[run.dir as usize]);
    }
    let mut heads = vec![0; links_found.len()];
    let next = |heads: &[usize]| {
        let runs = links_found.iter().zip(heads).enumerate();
        let runs = runs.filter_map(|(at, (found, head))| Some((local[found.runs.get(*head)?.dir as usize], at)));
        runs.min().map(|(_, at)| at)
    };
    while let Some(at) = next(&heads) {
        let run = &links_found[at].runs[heads[at]];
        heads[at] += 1;
        let device = links_found[at].devices[run.device as usize];
        for link in links_found[at].of(run) {
            if links.insert(device, link.inode) {
                let record = folders.get_mut(run.dir);
                record.own += link.units as i64 * UNIT;
                record.files += 1;
                record.newest = record.newest.max(link.modified);
            }
        }
    }
    drop(links_found);
    large_links.sort_by(|a, b| {
        let key = |l: &LargeLink| (l.device, l.file.inode, local[l.dir as usize]);
        key(a).cmp(&key(b)).then_with(|| a.file.name.cmp(&b.file.name))
    });
    for LargeLink { device, dir, file } in large_links {
        if links.insert(device, file.inode) {
            let record = folders.get_mut(dir);
            record.own += file.bytes;
            record.files += 1;
            record.saw(file.modified);
            if file.bytes >= large_files {
                large.push((dir, file));
            }
        }
    }
    large.sort_by(|a, b| (local[a.0 as usize], &a.1.name).cmp(&(local[b.0 as usize], &b.1.name)));

    // From here on parents are places in `sequence` too.
    for &id in &sequence {
        let record = folders.get_mut(id);
        if record.parent != NO_PARENT {
            record.parent = local[record.parent as usize];
        }
    }
    drop(local);

    // Backwards, every folder comes after all those inside it.
    let mut totals: Table<i64> = Table::new_in(Pages);
    totals.resize(sequence.len(), 0);
    let mut counts: Table<u32> = Table::new_in(Pages);
    counts.resize(sequence.len(), 0);
    for (at, &id) in sequence.iter().enumerate().rev() {
        let record = folders.get(id);
        let (parent, newest) = (record.parent, record.newest);
        totals[at] += record.own;
        counts[at] += record.files;
        if parent != NO_PARENT {
            let above = parent as usize;
            totals[above] += totals[at];
            counts[above] += counts[at];
            let above = folders.get_mut(sequence[above]);
            above.newest = above.newest.max(newest);
        }
    }

    let mut large = large.into_iter().peekable();
    for (at, &id) in sequence.iter().enumerate() {
        let record = folders.get(id);
        let mut files = Vec::new();
        while let Some((_, file)) = large.next_if(|(dir, _)| *dir == id) {
            files.push(file);
        }
        emit(WalkNode {
            local: at as i64,
            parent: if record.parent == NO_PARENT { -1 } else { record.parent as i64 },
            name: if at == 0 { path.to_owned() } else { String::from_utf8_lossy(folders.name(id)).into_owned() },
            own: record.own,
            own_files: record.files as i64,
            total: totals[at],
            files: counts[at] as i64,
            err: folders.error(id),
            newest: record.newest as i64,
            large: files,
        })?;
    }
    Ok(())
}

/// Allocated bytes of a file, or of a folder with everything in it. None
/// when there's nothing at `path`.
pub fn measure(path: &str) -> Option<i64> {
    if let Some(bytes) = system::file_bytes(&paths::native(path)) {
        return Some(bytes);
    }
    let mut total = None;
    walk(path, &WalkOptions::default(), |node| {
        if node.local == 0 && node.err != platform::ENOENT {
            total = Some(node.total);
        }
        Ok(())
    })
    .ok()?;
    total
}

/// Lists one folder without going into the ones inside.
pub(crate) struct Listing {
    pub own: i64,
    pub files: i64,
    pub newest: i64,
    pub folders: Vec<String>,
    pub large: Vec<WalkFile>,
}

/// Re-lists one folder for an update. `Err` is the errno it failed with.
/// Hard links are counted once per `links`, like a walk's.
pub(crate) fn relist(path: &str, device: u64, options: &WalkOptions, links: &HardLinks) -> Result<Listing, i32> {
    let native = paths::native(path);
    let walk = Walk::new(options, device, links);
    let meta = match system::root(&native) {
        Ok(Some(root)) => root.meta,
        Ok(None) => return Err(platform::ENOTDIR),
        Err(err) => return Err(err),
    };
    let mut folders = Vec::new();
    system::with_buffer(|buffer| {
        walk.list(&walk.own, Pending { path: native, parent: NO_PARENT, meta: Some(meta) }, buffer, &mut |f| {
            folders.push(f.path.file_name().unwrap_or_default().to_string_lossy().into_owned());
        });
    });
    let shard = walk.own.into_inner().unwrap();
    if let Some((_, block)) = &shard.filling
        && block.error(0) != 0
    {
        return Err(block.error(0));
    }
    let mut listing = Listing { own: 0, files: 0, newest: 0, folders, large: Vec::new() };
    assemble(path, vec![shard], links, options.large_files, &mut |node| {
        listing.own = node.own;
        listing.files = node.own_files;
        listing.newest = node.newest;
        listing.large = node.large;
        Ok(())
    })
    .map_err(|_| platform::EIO)?;
    Ok(listing)
}

/// A file as [`files`] found it.
pub(crate) struct FoundFile<'a> {
    pub path: &'a Path,
    /// Allocated on disk.
    pub bytes: i64,
    /// Set when it may have other names.
    pub link: Option<(u64, u64)>,
}

/// Hands every regular file under `path` on its own volume to `each`, or the
/// file at `path` itself. One thread, and nothing is kept: for questions the
/// index can't answer. `skip` gets folders' paths. None when cancelled, else
/// whether anything could be read.
pub(crate) fn files(
    path: &str,
    skip: &dyn Fn(&str) -> bool,
    cancelled: &(dyn Fn() -> bool + Sync),
    each: &mut dyn FnMut(FoundFile),
) -> Option<bool> {
    let _cloud = platform::CloudFilesStay::on_this_thread();
    let native = paths::native(path);
    let Ok(info) = std::fs::symlink_metadata(&native) else { return Some(false) };
    if info.is_file() {
        let bytes = system::file_bytes(&native).unwrap_or(0);
        let link = Identity::at(&native).map(|i| (i.device, i.inode));
        each(FoundFile { path: &native, bytes, link });
        return Some(true);
    }
    let Ok(Some(root)) = system::root(&native) else { return Some(false) };
    let options = WalkOptions { cancelled, ..Default::default() };
    let links = HardLinks::default();
    let walk = Walk::new(&options, root.device, &links);
    let mut pending = vec![native];
    let mut read_any = false;
    system::with_buffer(|buffer| {
        while let Some(folder) = pending.pop() {
            if cancelled() {
                return None;
            }
            if paths::from_native(&folder).is_some_and(|p| skip(&p)) {
                continue;
            }
            let outcome = system::list(&folder, None, &walk, buffer, &mut |entry| match entry.kind {
                EntryKind::Folder { native, .. } => pending.push(folder.join(native)),
                // A name that isn't text could be read as another file's.
                EntryKind::File { bytes, link, regular: true, .. } if paths::is_exact(entry.name) => {
                    each(FoundFile { path: &folder.join(entry.name), bytes, link });
                }
                EntryKind::File { .. } => {}
            });
            read_any |= outcome.err == 0;
        }
        Some(read_any)
    })
}

/// What a listing came to: the folder's own allocated bytes and
/// modification time, and the errno if it couldn't be read.
pub(crate) struct Outcome {
    pub meta: (i64, i64),
    pub err: i32,
}

pub(crate) struct Root {
    pub device: u64,
    pub meta: (i64, i64),
}

/// The device number of whatever is at `path`, links not followed.
pub fn device(path: &str) -> Option<u64> {
    system::device(Path::new(&paths::native(path)))
}

#[cfg(test)]
mod tests;

//! Measures every folder under a path, like `du -x`.
//!
//! Resource use is part of the contract, not a tuning detail:
//! - **Disk:** a spinning disk is read by one thread, since parallel reads
//!   make its head seek. Reading a folder doesn't update its access time
//!   where the system lets us say so, so a scan writes nothing.
//! - **CPU:** threads are capped (see [`Threads`]), small walks start none.
//! - **Memory:** one 40-byte record and the name per folder. Files are
//!   counted and dropped; only large ones and hard links are kept.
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
        /// How many entries it has, when the listing said so.
        entries: Option<u32>,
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

/// A folder while walking. 40 bytes; the name is in its block's `names`, and
/// its id says which block and where in it.
struct Record {
    parent: u32,
    files: u32,
    own: i64,
    newest: i64,
    name_at: u32,
    name_len: u32,
    err: i32,
}

/// Folders one thread found one after another. Blocks stay where they were
/// filled: a table that grows, or is put together from several, is in memory
/// twice while it's copied.
#[derive(Default)]
struct Block {
    names: String,
    records: Vec<Record>,
}

impl Block {
    fn name(&self, at: u32, len: u32) -> &str {
        &self.names[at as usize..(at + len) as usize]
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
    fn name(&self, id: u32) -> &str {
        let record = self.get(id);
        self.0[id as usize / BLOCK].name(record.name_at, record.name_len)
    }
    /// The name of a linked file; it's kept beside its folder's.
    fn link_name(&self, link: &LinkRecord) -> &str {
        self.0[link.dir as usize / BLOCK].name(link.name_at, link.name_len)
    }
    fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.iter().enumerate().flat_map(|(at, block)| (0..block.records.len()).map(move |i| (at * BLOCK + i) as u32))
    }
}

/// A file with more than one name, as one folder saw it.
struct LinkRecord {
    device: u64,
    inode: u64,
    dir: u32,
    bytes: i64,
    size: i64,
    modified: i64,
    name_at: u32,
    name_len: u32,
}

/// What one thread found.
#[derive(Default)]
struct Shard {
    /// The number of the block being filled, and the block.
    filling: Option<(u32, Block)>,
    full: Vec<(u32, Block)>,
    links: Vec<LinkRecord>,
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

    /// Keeps a name in the block being filled.
    fn keep_name(&mut self, name: &str) -> (u32, u32) {
        let (_, block) = self.filling.as_mut().expect("a folder is being listed");
        let at = block.names.len() as u32;
        block.names.push_str(name);
        (at, name.len() as u32)
    }
}

const NO_PARENT: u32 = u32::MAX;

struct Pending {
    path: PathBuf,
    parent: u32,
    meta: Option<(i64, i64)>,
    entries: Option<u32>,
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
        let (name_at, name_len) = shard.keep_name(&name);
        let mut record = Record { parent: folder.parent, files: 0, own: 0, newest: 0, name_at, name_len, err: 0 };
        let (mut files, mut bytes) = (0u64, 0i64);
        let options = self.options;

        let outcome = system::list(&folder.path, folder.meta, folder.entries, self, buffer, &mut |entry| match entry
            .kind
        {
            EntryKind::Folder { native, meta, entries } => {
                let path = folder.path.join(native);
                if !options.skip.is_empty() && paths::from_native(&path).is_some_and(|p| options.skip.contains(&p)) {
                    return;
                }
                found(Pending { path, parent: id, meta, entries });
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
                        let (name_at, name_len) = shard.keep_name(entry.name);
                        shard.links.push(LinkRecord {
                            device,
                            inode,
                            dir: id,
                            bytes: allocated,
                            size,
                            modified,
                            name_at,
                            name_len,
                        });
                        return;
                    }
                }
                record.own += allocated;
                record.files += 1;
                record.newest = record.newest.max(modified);
                if regular && allocated >= options.large_files {
                    let file = WalkFile { name: entry.name.to_owned(), bytes: allocated, size, modified, inode };
                    shard.large.push((id, file));
                }
            }
        });
        let (own, modified) = outcome.meta;
        record.own += own;
        record.newest = record.newest.max(self.plausible(modified));
        record.err = outcome.err;
        shard.block(&self.next).1.records.push(record);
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

    let mut pending = vec![Pending { path: native, parent: NO_PARENT, meta: Some(root.meta), entries: None }];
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
    let mut linked: Vec<LinkRecord> = Vec::new();
    let mut large: Vec<(u32, WalkFile)> = Vec::new();
    for mut shard in shards {
        blocks.append(&mut shard.full);
        blocks.extend(shard.filling);
        linked.append(&mut shard.links);
        large.append(&mut shard.large);
    }
    // Every number was handed out once, and its block kept.
    blocks.sort_unstable_by_key(|(number, _)| *number);
    let mut folders = Folders(blocks.into_iter().map(|(_, block)| block).collect());
    // Ids go up to here; the last block of each thread leaves a gap.
    let ids = folders.0.len() * BLOCK;

    // Folders by parent, then by name.
    let mut order: Vec<u32> = folders.ids().collect();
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
    // Where each folder's subfolders start in `order`.
    let mut first = vec![u32::MAX; ids];
    for (at, &id) in order.iter().enumerate() {
        let parent = folders.get(id).parent;
        if parent != NO_PARENT && first[parent as usize] == u32::MAX {
            first[parent as usize] = at as u32;
        }
    }

    // Path order: `sequence[local] = id`, `local[id]` the other way.
    let mut sequence: Vec<u32> = Vec::with_capacity(order.len());
    let mut local = vec![0u32; ids];
    let mut stack = vec![order[0]];
    while let Some(id) = stack.pop() {
        local[id as usize] = sequence.len() as u32;
        sequence.push(id);
        let start = first[id as usize];
        if start != u32::MAX {
            let mark = stack.len();
            stack.extend(order[start as usize..].iter().take_while(|c| folders.get(**c).parent == id));
            stack[mark..].reverse();
        }
    }
    drop(order);
    drop(first);

    // Each hard-linked file counts once, in the first folder that names it.
    linked.sort_unstable_by(|a, b| {
        (a.device, a.inode, local[a.dir as usize], folders.link_name(a)).cmp(&(
            b.device,
            b.inode,
            local[b.dir as usize],
            folders.link_name(b),
        ))
    });
    let mut previous = None;
    for link in &linked {
        let key = (link.device, link.inode);
        if previous.replace(key) == Some(key) || !links.insert(link.device, link.inode) {
            continue;
        }
        let record = folders.get_mut(link.dir);
        record.own += link.bytes;
        record.files += 1;
        record.newest = record.newest.max(link.modified);
        if link.bytes >= large_files {
            large.push((
                link.dir,
                WalkFile {
                    name: folders.link_name(link).to_owned(),
                    bytes: link.bytes,
                    size: link.size,
                    modified: link.modified,
                    inode: link.inode,
                },
            ));
        }
    }
    drop(linked);

    // Backwards, every folder comes after all those inside it. From here on
    // by place in `sequence`.
    let mut totals: Vec<(i64, i64)> = vec![(0, 0); sequence.len()];
    for (at, &id) in sequence.iter().enumerate().rev() {
        let record = folders.get(id);
        let (parent, newest) = (record.parent, record.newest);
        totals[at].0 += record.own;
        totals[at].1 += record.files as i64;
        if parent != NO_PARENT {
            let (total, files) = totals[at];
            let above = &mut totals[local[parent as usize] as usize];
            above.0 += total;
            above.1 += files;
            let above = folders.get_mut(parent);
            above.newest = above.newest.max(newest);
        }
    }

    large.sort_by(|a, b| (local[a.0 as usize], &a.1.name).cmp(&(local[b.0 as usize], &b.1.name)));
    let mut large = large.into_iter().peekable();
    for (at, &id) in sequence.iter().enumerate() {
        let record = folders.get(id);
        let mut files = Vec::new();
        while let Some((_, file)) = large.next_if(|(dir, _)| *dir == id) {
            files.push(file);
        }
        emit(WalkNode {
            local: at as i64,
            parent: if record.parent == NO_PARENT { -1 } else { local[record.parent as usize] as i64 },
            name: if at == 0 { path.to_owned() } else { folders.name(id).to_owned() },
            own: record.own,
            own_files: record.files as i64,
            total: totals[at].0,
            files: totals[at].1,
            err: record.err,
            newest: record.newest,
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
        walk.list(
            &walk.own,
            Pending { path: native, parent: NO_PARENT, meta: Some(meta), entries: None },
            buffer,
            &mut |f| {
                folders.push(f.path.file_name().unwrap_or_default().to_string_lossy().into_owned());
            },
        );
    });
    let shard = walk.own.into_inner().unwrap();
    if let Some(record) = shard.filling.as_ref().and_then(|(_, block)| block.records.first())
        && record.err != 0
    {
        return Err(record.err);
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
            let outcome = system::list(&folder, None, None, &walk, buffer, &mut |entry| match entry.kind {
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

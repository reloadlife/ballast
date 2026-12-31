use std::sync::Mutex;

use rustc_hash::FxHashMap;

const SHARDS: usize = 32;
/// Inodes covered by one block of the set.
const BLOCK_BITS: u64 = 4096;

/// Hard-linked files already counted. One walk keeps its own; the walks and
/// re-listings of one update share one, so a file with several names is
/// counted once there too.
///
/// A bitmap in 512-byte blocks: file numbers come in runs, so millions of
/// them take a few megabytes where a hash set would take a hundred.
pub struct HardLinks {
    shards: [Mutex<Shard>; SHARDS],
}

/// Blocks by device and block number.
type Shard = FxHashMap<(u64, u64), Box<Block>>;

type Block = [u64; (BLOCK_BITS / 64) as usize];

impl Default for HardLinks {
    fn default() -> Self {
        Self { shards: std::array::from_fn(|_| Mutex::default()) }
    }
}

impl HardLinks {
    /// True the first time a file is seen.
    pub fn insert(&self, device: u64, inode: u64) -> bool {
        let (block, bit) = (inode / BLOCK_BITS, inode % BLOCK_BITS);
        let mut shard = self.shards[block as usize % SHARDS].lock().unwrap();
        let block = shard.entry((device, block)).or_insert_with(|| Box::new([0; (BLOCK_BITS / 64) as usize]));
        let (word, mask) = (&mut block[(bit / 64) as usize], 1u64 << (bit % 64));
        let new = *word & mask == 0;
        *word |= mask;
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_file_is_new_once_per_device() {
        let links = HardLinks::default();
        for inode in [0, 1, 63, 64, 4095, 4096, u64::MAX] {
            assert!(links.insert(1, inode));
            assert!(!links.insert(1, inode));
            assert!(links.insert(2, inode));
        }
    }
}

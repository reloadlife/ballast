use std::sync::Mutex;

use rustc_hash::FxHashMap;

const SHARDS: usize = 32;

/// Hard-linked files already counted. One walk keeps its own; the walks and
/// re-listings of one update share one, so a file with several names is
/// counted once there too.
///
/// A bitmap in words of 64: file numbers mostly come in runs, so a word
/// stands for many of them, and one far from the others still takes only
/// its own word.
#[derive(Default)]
pub struct HardLinks {
    shards: [Mutex<Shard>; SHARDS],
}

/// Words by device and number.
type Shard = FxHashMap<(u64, u64), u64>;

impl HardLinks {
    /// True the first time a file is seen.
    pub fn insert(&self, device: u64, inode: u64) -> bool {
        let (word, mask) = (inode / 64, 1u64 << (inode % 64));
        let mut shard = self.shards[word as usize % SHARDS].lock().unwrap();
        let seen = shard.entry((device, word)).or_default();
        let new = *seen & mask == 0;
        *seen |= mask;
        new
    }

    #[cfg(test)]
    fn bytes(&self) -> usize {
        self.shards.iter().map(|s| s.lock().unwrap().capacity() * (size_of::<((u64, u64), u64)>() + 1) * 8 / 7).sum()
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

    /// On a disk in use for years they can be anywhere.
    #[test]
    fn file_numbers_far_apart_take_little_room() {
        let (apart, together) = (HardLinks::default(), HardLinks::default());
        for n in 0..200_000 {
            assert!(apart.insert(1, n * 9_973));
            assert!(together.insert(1, 5_000_000 + n));
        }
        assert!(apart.bytes() < 200_000 * 64, "{} bytes", apart.bytes());
        assert!(together.bytes() < 200_000, "{} bytes", together.bytes());
    }
}

//! Tables that leave nothing behind.
//!
//! Allocators keep what's freed for later. After a full scan that's as much
//! as everything the scan held, while SQLite sorts the index with a heap of
//! its own beside it. A big table here has pages of its own, which the system
//! gets back as soon as it's dropped.

use std::alloc::Layout;
use std::ptr::NonNull;

use allocator_api2::alloc::{AllocError, Allocator, Global};

pub type Table<T> = allocator_api2::vec::Vec<T, Pages>;

/// From here on an allocation gets its own pages. Smaller ones, as in the
/// many small walks of an update, aren't worth the system calls.
#[cfg(unix)]
const BIG: usize = 32 * 1024;

#[derive(Clone, Copy, Default)]
pub struct Pages;

// SAFETY: blocks stay where they are until they're deallocated, any copy of
// this can do that, and a block's layout alone says where it came from.
unsafe impl Allocator for Pages {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        #[cfg(unix)]
        if layout.size() >= BIG {
            let flags = libc::MAP_PRIVATE | libc::MAP_ANON;
            // SAFETY: a new mapping, wherever the system wants it. Pages are
            // aligned far beyond what any table's items need.
            let at = unsafe {
                libc::mmap(std::ptr::null_mut(), layout.size(), libc::PROT_READ | libc::PROT_WRITE, flags, -1, 0)
            };
            let at = if at == libc::MAP_FAILED { None } else { NonNull::new(at.cast()) };
            return at.map(|at| NonNull::slice_from_raw_parts(at, layout.size())).ok_or(AllocError);
        }
        Global.allocate(layout)
    }

    unsafe fn deallocate(&self, at: NonNull<u8>, layout: Layout) {
        #[cfg(unix)]
        if layout.size() >= BIG {
            // SAFETY: `allocate` mapped it with this size, and it's no longer used.
            unsafe { libc::munmap(at.as_ptr().cast(), layout.size()) };
            return;
        }
        // SAFETY: `allocate` got it from here, with this layout.
        unsafe { Global.deallocate(at, layout) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_keep_what_is_in_them() {
        let mut table = Table::new_in(Pages);
        for n in 0..100_000u32 {
            table.push(n);
        }
        assert!(table.iter().copied().eq(0..100_000));
        table.truncate(9_000);
        table.shrink_to_fit();
        table.extend(9_000..9_010);
        assert!(table.iter().copied().eq(0..9_010));
        table.truncate(10);
        table.shrink_to_fit();
        assert!(table.iter().copied().eq(0..10));
    }
}

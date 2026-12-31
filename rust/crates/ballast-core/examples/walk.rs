//! What a walk costs: `walk <folder> [threads]`. Numbers for the change that
//! touches the walker, and for picking its limits.
use ballast_core::walker::{Threads, WalkOptions, walk};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: walk <folder> [threads]");
    let threads = args.next().and_then(|t| t.parse().ok()).map_or(Threads::Auto, Threads::Exactly);
    let start = std::time::Instant::now();
    let (mut folders, mut root) = (0u64, None);
    walk(&path, &WalkOptions { threads, ..Default::default() }, |node| {
        folders += 1;
        root.get_or_insert(node);
        Ok(())
    })
    .unwrap();
    let root = root.unwrap();
    println!("{} bytes, {} files, {folders} folders in {:.3}s", root.total, root.files, start.elapsed().as_secs_f64());
}

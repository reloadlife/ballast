//! Compares this walker with the Swift app's, folder by folder.
//!
//! `parity <plist>`: the file is what `Ballast --admin-scan <plist> <folders…>`
//! wrote. Fails when a total differs, or a folder does for any reason but a
//! hard-linked file counting under another of its names.
use std::collections::BTreeMap;
use std::time::Instant;

use ballast_core::paths;
use ballast_core::walker::{WalkNode, WalkOptions, walk};

#[derive(serde::Deserialize)]
struct Scanned {
    path: String,
    nodes: Vec<WalkNode>,
}

fn by_path(nodes: Vec<WalkNode>) -> BTreeMap<String, WalkNode> {
    let mut nodes = nodes;
    nodes.sort_by_key(|n| n.local);
    let mut paths: Vec<String> = Vec::with_capacity(nodes.len());
    for node in &nodes {
        let path = match node.parent {
            -1 => node.name.clone(),
            parent => paths::join(&paths[parent as usize], &node.name),
        };
        paths.push(path);
    }
    paths.into_iter().zip(nodes).collect()
}

fn main() {
    let file = std::env::args().nth(1).expect("usage: parity <plist>");
    let scanned: Vec<Scanned> = plist::from_file(file).expect("a plist from --admin-scan");
    let mut failed = false;
    for swift in scanned {
        let start = Instant::now();
        let mut nodes = Vec::new();
        walk(&swift.path, &WalkOptions::default(), |node| {
            nodes.push(node);
            Ok(())
        })
        .unwrap();
        let seconds = start.elapsed().as_secs_f64();
        let (rust, swift_nodes) = (by_path(nodes), by_path(swift.nodes));
        let (a, b) = (&rust[&swift.path], &swift_nodes[&swift.path]);
        println!("{}: {} folders, {} files, {} bytes in {seconds:.2}s", swift.path, rust.len(), a.files, a.total);
        if (a.total, a.files, rust.len()) != (b.total, b.files, swift_nodes.len()) {
            println!("  TOTALS DIFFER: Swift has {} folders, {} files, {} bytes", swift_nodes.len(), b.files, b.total);
            failed = true;
        }
        // Files that moved between folders cancel out; real differences don't.
        let (mut moved, mut bytes, mut files) = (0, 0, 0);
        for (path, r) in &rust {
            let Some(s) = swift_nodes.get(path) else {
                println!("  only in Rust: {path}");
                failed = true;
                continue;
            };
            if (r.own, r.own_files, r.err) != (s.own, s.own_files, s.err) {
                moved += 1;
                bytes += r.own - s.own;
                files += r.own_files - s.own_files;
                if moved <= 5 {
                    println!("  {path}: {}/{}/{} vs {}/{}/{}", r.own, r.own_files, r.err, s.own, s.own_files, s.err);
                }
                failed |= r.err != s.err;
            }
        }
        println!("  {moved} folders count a hard-linked file differently (net {bytes} bytes, {files} files)");
        failed |= (bytes, files) != (0, 0);
    }
    std::process::exit(failed as i32);
}

#!/usr/bin/env python3
"""Full scans by the Swift and the Rust engine, side by side.

    scripts/benchmark-scan.py <Ballast binary> [--files 300000] [--disk]

Makes a tree of small files, scans it with both engines in turn, a process
for each scan, and prints a Markdown table of medians. `--disk` also scans the
whole startup disk once with each. Cold runs need `sudo purge` without a
password, as on a CI runner, and are left out elsewhere.
"""
import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile

ENGINES = ["swift", "rust"]


def make_tree(root, files):
    """Projects of folders six deep: eight files to a folder, as in node_modules."""
    made = 0
    block = b"x" * 9_000
    while made < files:
        project = os.path.join(root, f"group{made // 40_000}", f"project{made // 4_000}")
        for number in range(500):
            folder = os.path.join(project, f"a{number % 5}", f"b{number % 25}", f"package-{number}", "lib")
            os.makedirs(folder, exist_ok=True)
            for name in range(8):
                with open(os.path.join(folder, f"module-{name}.js"), "wb") as file:
                    file.write(block[: 200 + (number * name * 37) % 8_800])
            made += 8
    return made


def scan(binary, engine, root, scratch):
    index = os.path.join(scratch, "index", "index.sqlite")
    output = subprocess.run([binary, "--benchmark-scan", engine, root, index], check=True, capture_output=True, text=True)
    result = json.loads(output.stdout)
    for phase in ("walk", "rows"):
        for key, value in result.pop(phase).items():
            result[f"{phase}.{key}"] = value
    return result


def purge():
    return subprocess.run(["sudo", "-n", "purge"], capture_output=True).returncode == 0


def table(title, runs):
    """`runs` maps an engine to its results."""
    median = {e: {k: statistics.median(r[k] for r in runs[e]) for k in runs[e][0]} for e in ENGINES}
    first = median["swift"]
    print(f"\n### {title}\n\n{first['folders']:,.0f} folders, {first['files']:,.0f} files, "
          f"{first['bytes'] / 1e9:,.1f} GB; median of {len(runs['swift'])}\n")
    print("| | Swift | Rust | Rust is |\n|---|---:|---:|---|")
    for key, name, unit, size in [("seconds", "Time", "s", 1), ("processorSeconds", "Processor time", "s", 1),
                                  ("peakMemory", "Peak memory", "MB", 1e6), ("bytesWritten", "Written to disk", "MB", 1e6)]:
        swift, rust = (median[e][key] / size for e in ENGINES)
        ratio = f"{swift / rust:.1f}x less" if 0 < rust <= swift else f"{rust / max(swift, 1e-9):.1f}x more"
        print(f"| {name} | {swift:,.2f} {unit} | {rust:,.2f} {unit} | {ratio} |")
    print("\n| Phase | Swift | Rust |\n|---|---:|---:|")
    phases = [("Measuring", None, "walk."), ("Writing rows", "walk.", "rows."), ("Indexes and saving", "rows.", "")]
    for name, before, until in phases:
        cells = []
        for engine in ENGINES:
            took = lambda key: median[engine][until + key] - (median[engine][before + key] if before else 0)
            cells.append(f"{took('seconds'):,.2f} s, {took('bytesWritten') / 1e6:,.1f} MB")
        print(f"| {name} | {cells[0]} | {cells[1]} |")
    print("\n| Memory | Swift | Rust |\n|---|---:|---:|")
    for name, key in [("Most while measuring", "walk.peakMemory"), ("Most until the rows are in", "rows.peakMemory"),
                      ("Left when the indexes start", "rows.memory"), ("Most in all", "peakMemory")]:
        print(f"| {name} | " + " | ".join(f"{median[e][key] / 1e6:,.1f} MB" for e in ENGINES) + " |")
    sizes = [f"{median[e]['indexSize'] / 1e6:,.1f} MB" for e in ENGINES]
    print(f"\nIndex: {sizes[0]} by Swift, {sizes[1]} by Rust. Swift writes rows while it measures.")
    spread = "; ".join(f"{e}: " + ", ".join(f"{r['seconds']:.2f}" for r in runs[e]) for e in ENGINES)
    print(f"\nEvery time, in seconds: {spread}")
    keys = ("folders", "files", "bytes")
    return {e: tuple(median[e][k] for k in keys) for e in ENGINES}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--files", type=int, default=300_000)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--disk", action="store_true")
    options = parser.parse_args()
    # The root row's path has to be the real one, not /tmp's link.
    with tempfile.TemporaryDirectory(dir=os.path.realpath(tempfile.gettempdir())) as scratch:
        root = os.path.join(scratch, "tree")
        make_tree(root, options.files)
        for engine in ENGINES:
            scan(options.binary, engine, root, scratch)  # warms the cache for both
        # In turns, so a busy moment hits both.
        warm = {e: [] for e in ENGINES}
        for _ in range(options.runs):
            for engine in ENGINES:
                warm[engine].append(scan(options.binary, engine, root, scratch))
        found = table("A tree of small files, already in memory", warm)
        if found["swift"] != found["rust"]:
            sys.exit(f"The engines measured different things: {found}")
        if purge():
            cold = {e: [] for e in ENGINES}
            for _ in range(3):
                for engine in ENGINES:
                    purge()
                    cold[engine].append(scan(options.binary, engine, root, scratch))
            table("The same tree, read from the disk", cold)
        if options.disk:
            whole = {e: [] for e in ENGINES}
            for engine in ENGINES:
                purge()
                whole[engine].append(scan(options.binary, engine, "/System/Volumes/Data", scratch))
            table("The whole startup disk, read from the disk", whole)
        print("\nThe Mac app switches to Rust only when it takes at most half the time.")


if __name__ == "__main__":
    main()

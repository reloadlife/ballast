#!/usr/bin/env python3
"""Writes the licence texts of every crate in the app and the command to one file, and fails
on a licence that isn't known to fit the AGPL.

    third-party.py <file>
"""

import json
import re
import subprocess
import sys
from pathlib import Path

FITS = {
    "MIT", "MIT-0", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "0BSD", "Unicode-3.0",
    "CC0-1.0", "MPL-2.0", "Unlicense", "BSL-1.0", "AGPL-3.0-only",
}
here = Path(__file__).resolve().parent.parent


def fits(expression):
    """OR needs one side that fits, AND needs both."""
    text = expression.replace("/", " OR ").replace("Apache-2.0 WITH LLVM-exception", "Apache-2.0")
    names = set(re.findall(r"[\w.-]+", text)) - {"OR", "AND"}
    for name in sorted(names, key=len, reverse=True):
        text = re.sub(rf"(?<![\w.-]){re.escape(name)}(?![\w.-])", str(name in FITS), text)
    return eval(text.replace("OR", "or").replace("AND", "and"))


host = re.search(r"host: (\S+)", subprocess.check_output(["rustc", "-vV"], text=True))[1]
found = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", host],
    cwd=here,
))
packages = {p["id"]: p for p in found["packages"]}
needs = {n["id"]: n["deps"] for n in found["resolve"]["nodes"]}
queue = [p["id"] for p in packages.values() if p["name"] in ("ballast-desktop", "ballast-cli")]
inside = set()
while queue:
    package = queue.pop()
    if package not in inside:
        inside.add(package)
        # What only builds or tests the app isn't in it.
        queue += [d["pkg"] for d in needs[package] if any(k["kind"] is None for k in d["dep_kinds"])]

crates = sorted((packages[i] for i in inside if packages[i]["source"]), key=lambda p: (p["name"], p["version"]))
bad = [f"{p['name']}: {p['license']}" for p in crates if not fits(p["license"] or "none")]
if bad:
    sys.exit("Not known to fit the AGPL:\n" + "\n".join(bad))

# Most crates share a few texts: each is written once, with who uses it.
texts = {}
for crate in crates:
    folder = Path(crate["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir()) if re.match(r"(?i)(licen[sc]e|copying|notice)", f.name) and f.is_file()]
    name = f"{crate['name']} {crate['version']} ({crate['license']})"
    for file in files:
        texts.setdefault(file.read_text(encoding="utf-8", errors="replace").strip(), []).append(name)
    if not files:
        texts.setdefault(f"See {crate['repository'] or 'https://crates.io/crates/' + crate['name']}", []).append(name)
for folder in ("fonts", "icons"):
    texts[(here / "assets" / folder / "LICENSE").read_text(encoding="utf-8").strip()] = [f"The {folder} in the app"]

line = "=" * 80
with open(sys.argv[1], "w", encoding="utf-8") as output:
    for text, names in texts.items():
        output.write(f"{line}\n" + "\n".join(dict.fromkeys(names)) + f"\n{line}\n\n{text}\n\n")
print(f"{len(crates)} crates, {len(texts)} texts")

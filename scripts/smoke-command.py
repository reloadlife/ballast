#!/usr/bin/env python3
"""The `ballast` command as it ships: inside Ballast.app, called by a link.

    scripts/smoke-command.py Ballast.app

Scans this Mac, cleans a folder it made and puts it back, so it only runs on
a machine that's thrown away (CI).
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

if not os.environ.get("CI"):
    sys.exit("This scans and cleans for real. It only runs in CI.")

app = Path(sys.argv[1]).resolve()
program = app / "Contents/MacOS/Ballast"
link = Path(tempfile.mkdtemp()) / "ballast"
link.symlink_to(program)
support = Path.home() / "Library/Application Support/Ballast"


def run(*line, fails=False, text=None, **variables):
    start = time.monotonic()
    done = subprocess.run(
        [link, *line], capture_output=True, text=True, input=text, timeout=600, env={**os.environ, **variables}
    )
    print(f"{time.monotonic() - start:6.2f}s  ballast {' '.join(line)}", flush=True)
    if (done.returncode != 0) != fails:
        sys.exit(f"exit code {done.returncode}\n{done.stdout[-3000:]}\n{done.stderr[-3000:]}")
    return done.stdout


def ask(*line, **options):
    return json.loads(run("--json", *line, **options))


cargo = (Path(__file__).parent / "../rust/Cargo.toml").read_text()
version = re.search(r'^version = "(.+)"', cargo, re.M)[1]
assert run("--version").strip() == f"ballast {version}"
assert "duplicates" in run("--help")
run("no-such-command", fails=True)

project = Path.home() / "ballast-smoke"
modules = project / "node_modules"
modules.mkdir(parents=True)
(project / "package.json").write_text("{}")
(modules / "file").write_bytes(os.urandom(3_000_000))
ask("scan", "--full")

# The widget and the app read what the command wrote.
run("--check-space")
status = json.loads((support / "status.json").read_text())
assert status["segments"] and status["scannedAt"], status

rust = {i["path"]: i for i in ask("list", "--limit", "100000")["items"]}
assert rust[str(modules)]["can_clean"], rust.get(str(modules))
# The Swift commands it took over from: agents were set up with their answers.
swift = subprocess.run([link, "list", "--json", "--limit", "100000"], capture_output=True, text=True,
                       env={**os.environ, "BALLAST_RUST": "none"})
swift = {i["path"]: i for i in json.loads(swift.stdout)["items"]}
missing = set(next(iter(swift.values()))) - set(next(iter(rust.values())))
assert not missing, f"agents were told these, and no longer are: {missing}"
laxer = [p for p, i in rust.items() if i["can_clean"] and p in swift and not swift[p]["can_clean"]]
assert not laxer, f"the Swift rules refuse these: {laxer}"
print(f"{len(rust)} items, {len(swift)} from Swift; only one has: {sorted(set(rust) ^ set(swift))[:20]}")

preview = ask("clean", str(modules))
assert preview["preview"] and modules.exists()
assert ask("clean", "--yes", str(modules))["items"][0]["path"] == str(modules)
assert not modules.exists()
ask("undo")
assert (modules / "file").exists()

messages = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
    {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "disk_status", "arguments": {}}},
]
answers = [json.loads(a) for a in run("mcp", text="".join(json.dumps(m) + "\n" for m in messages)).splitlines()]
tools = {t["name"] for t in answers[1]["result"]["tools"]}
old = {"disk_status", "list_cleanable", "folder_sizes", "explain_path", "clean", "put_back", "update_index"}
assert old < tools, tools
assert not answers[2]["result"]["isError"], answers[2]

for line in [
    ["status"], ["next"], ["folder", str(Path.home())], ["overview"], ["search", "node_modules"], ["large"],
    ["hotspots"], ["grew"], ["duplicates"], ["disks"], ["explain", str(modules)], ["monitor"], ["top"], ["sensors"],
    ["projects"], ["worktrees"], ["apps"], ["installers"], ["media"], ["history"], ["settings"], ["auto-clean"],
]:  # fmt: skip
    ask(*line)

# What starting the app's program costs over the command by itself.
runs = sorted(
    (lambda start: (subprocess.run([link, "history"], stdout=subprocess.DEVNULL), time.monotonic() - start)[1])(time.monotonic())
    for _ in range(9)
)
print(f"\nballast history: {runs[4] * 1000:.0f} ms (median of 9)")
print(f"The program is {program.stat().st_size / 1e6:.1f} MB")

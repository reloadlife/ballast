//! The commands as tools over the Model Context Protocol, one JSON-RPC
//! message per line on stdin and stdout.
//!
//! Each call runs this binary again with the matching command: a server can
//! stay open for days, and a fresh process always judges by what's open now
//! and holds no memory in between.

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::process::Stdio;

use ballast_core::Result;
use ballast_core::system::System;
use serde_json::{Map, Value, json};

const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Ballast measures what fills this computer's disk and cleans what is safe to remove. \
Start with disk_status, then list_cleanable; what_grew, largest_files and folder_sizes say where space went. Clean only what the person agreed to: call clean without confirm first, \
show them the preview, then call it again with confirm. Cleaned items go to the Trash and put_back returns them; \
their space comes back only when the person empties the Trash. Items with can_clean false need the person: \
say why, and don't remove them another way.";

type Arguments = Map<String, Value>;
type Line = std::result::Result<Vec<String>, String>;

struct Tool {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    properties: Value,
    required: &'static [&'static str],
    /// None for tools that only read.
    destructive: Option<bool>,
    /// The command line for a call's arguments. `--` goes before paths, so
    /// none can turn into an option.
    command: fn(&Arguments) -> Line,
}

const KINDS: [&str; 4] = ["video", "archive", "vm", "other"];
const PERIODS: [&str; 4] = ["last-open", "day", "week", "month"];

/// A tool that changes nothing. Its only required argument is `text`.
fn reading(
    name: &'static str,
    title: &'static str,
    description: &'static str,
    properties: Value,
    command: fn(&Arguments) -> Line,
) -> Tool {
    let required: &[&str] = if properties.get("text").is_some() { &["text"] } else { &[] };
    Tool { name, title, description, properties, required, destructive: None, command }
}

fn tools() -> Vec<Tool> {
    let limit = json!({"type": "integer", "minimum": 1, "description": "How many to return."});
    let min_mb = json!({"type": "integer", "minimum": 0, "description": "Leave out anything smaller, in megabytes."});
    let mut tools = vec![
        Tool {
            name: "disk_status",
            title: "Disk status",
            description: "Free space, capacity, what fills the disk, how much is safe to clean and when the disk was last scanned.",
            properties: json!({}),
            required: &[],
            destructive: None,
            command: |_| Ok(vec!["status".into()]),
        },
        Tool {
            name: "list_cleanable",
            title: "List what can be cleaned",
            description: "Caches, build output, developer tools' data and big untouched folders, largest first, each with a size, a \
                verdict (safe, quit_app_first, check_first, blocked), the reason, and can_clean: whether the clean tool accepts it.",
            properties: json!({
                "min_mb": min_mb, "limit": limit,
            }),
            required: &[],
            destructive: None,
            command: |a| {
                Ok([vec!["list".into()], number(a, "min_mb", "--min")?, number(a, "limit", "--limit")?].concat())
            },
        },
        Tool {
            name: "folder_sizes",
            title: "What fills a folder",
            description: "The largest folders and files directly inside a folder, from Ballast's index, so it answers at once for any size of folder.",
            properties: json!({
                "path": {"type": "string", "description": "Absolute path of the folder. The home folder if left out."}, "limit": limit,
            }),
            required: &[],
            destructive: None,
            command: |a| {
                let path = a.get("path").map(|p| paths(std::slice::from_ref(p))).transpose()?.unwrap_or_default();
                Ok([vec!["folder".into()], number(a, "limit", "--limit")?, vec!["--".into()], path].concat())
            },
        },
        Tool {
            name: "explain_path",
            title: "Explain a path",
            description: "What a file or folder is, which app or tool made it, what happens if it's removed, whether that is safe, and \
                can_clean: whether the clean tool accepts it. Changes nothing.",
            properties: json!({"path": {"type": "string", "description": "Absolute path."}}),
            required: &["path"],
            destructive: None,
            command: |a| {
                let path = paths(std::slice::from_ref(a.get("path").unwrap_or(&Value::Null)))?;
                Ok([vec!["explain".into(), "--".into()], path].concat())
            },
        },
        Tool {
            name: "update_index",
            title: "Scan for changes",
            description: "Brings Ballast's index up to date. Usually seconds on macOS; full, and every scan on Linux and Windows, reads \
                the whole disk, which can take minutes, so ask first. On macOS it needs Full Disk Access for the app that runs this server.",
            properties: json!({"full": {"type": "boolean", "description": "Read the whole disk again."}}),
            required: &[],
            destructive: Some(false),
            command: |a| {
                Ok(if a.get("full") == Some(&Value::Bool(true)) {
                    vec!["scan".into(), "--full".into()]
                } else {
                    vec!["scan".into()]
                })
            },
        },
        reading(
            "find_folders",
            "Find folders by name",
            "Folders anywhere on the disk with this text in their name, largest first.",
            json!({"text": {"type": "string", "description": "Part of a folder's name."}, "limit": limit}),
            |a| {
                let text = a.get("text").and_then(Value::as_str).filter(|t| !t.trim().is_empty());
                let text = text.ok_or("text must be part of a folder's name.")?;
                Ok([vec!["search".into()], number(a, "limit", "--limit")?, vec!["--".into(), text.into()]].concat())
            },
        ),
        reading(
            "largest_files",
            "The largest files",
            "The largest single files on the disk. Files under 50 MB aren't listed one by one.",
            json!({
                "kind": {"type": "string", "enum": KINDS, "description": "Only this kind; archive includes disk images and installers."},
                "min_mb": min_mb, "limit": limit,
            }),
            |a| {
                let options =
                    [number(a, "min_mb", "--min")?, number(a, "limit", "--limit")?, choice(a, "kind", &KINDS)?];
                Ok([vec!["large".into()], options.concat()].concat())
            },
        ),
        reading(
            "space_hotspots",
            "Where space concentrates",
            "The folders that hold a lot themselves, not just through one folder further down. Good for finding what's unusual.",
            json!({"min_mb": min_mb, "limit": limit}),
            |a| Ok([vec!["hotspots".into()], number(a, "min_mb", "--min")?, number(a, "limit", "--limit")?].concat()),
        ),
        reading(
            "what_grew",
            "Which folders grew",
            "The folders that grew most since an earlier scan. Answers \"where did my space go?\".",
            json!({"since": {"type": "string", "enum": PERIODS, "description": "How far back to compare."}, "limit": limit}),
            |a| Ok([vec!["grew".into()], choice(a, "since", &PERIODS)?, number(a, "limit", "--limit")?].concat()),
        ),
        reading(
            "find_duplicates",
            "Find duplicate files",
            "Large files with the same contents. It has to read files of equal size, so the first time can take minutes. A person \
                removes copies with `ballast duplicates --review`; no tool here does.",
            json!({"min_mb": min_mb, "limit": limit}),
            |a| {
                let options = [number(a, "min_mb", "--min")?, number(a, "limit", "--limit")?];
                Ok([vec!["duplicates".into(), "--background".into()], options.concat()].concat())
            },
        ),
        reading(
            "list_disks",
            "Disks",
            "The disks, connected or not, and how old what Ballast knows about each is.",
            json!({}),
            |_| Ok(vec!["disks".into()]),
        ),
        reading(
            "system_data",
            "What System Data is",
            "What the space called \"System Data\" consists of, and what can be done about each part.",
            json!({}),
            |_| Ok(vec!["system-data".into()]),
        ),
        reading(
            "list_snapshots",
            "Snapshots",
            "Snapshots by Snapper, Timeshift and ZFS on Linux, restore points and shadow copies on Windows: what each is of, why it \
                stays if it has to, and what they take where that's known. A person removes \
                them with `ballast snapshots remove`, for good; no tool here does.",
            json!({}),
            |_| Ok(vec!["snapshots".into()]),
        ),
        reading(
            "open_deleted_files",
            "Deleted files still open",
            "Deleted files that programs still have open. Their space comes back when the program is quit.",
            json!({}),
            |_| Ok(vec!["open-deleted".into()]),
        ),
        reading(
            "list_projects",
            "Projects",
            "Code projects with their build folders' size and when somebody last worked on them.",
            json!({"idle_days": {"type": "integer", "minimum": 0, "description": "Only projects untouched for this many days."}, "limit": limit}),
            |a| {
                Ok([vec!["projects".into()], number(a, "idle_days", "--idle")?, number(a, "limit", "--limit")?]
                    .concat())
            },
        ),
        reading(
            "list_apps",
            "Unused apps",
            "Installed apps nobody opened for months, as far as the system records that, with size, package and whether anything stops \
                uninstalling them. All of them with all. Many apps have no record of being opened, which doesn't make them unused. A \
                person uninstalls with `ballast uninstall`; no tool here does.",
            json!({"all": {"type": "boolean", "description": "Every app, however recently it was opened."}}),
            |a| {
                let all = if a.get("all") == Some(&Value::Bool(true)) { vec!["--all".into()] } else { Vec::new() };
                Ok([vec!["apps".into()], all].concat())
            },
        ),
        reading(
            "list_worktrees",
            "Git worktrees",
            "Extra Git worktrees, and for each whether removing it would lose anything. A person removes them; no tool here does.",
            json!({"repository": {"type": "string", "description": "Absolute path of one repository. All of them if left out."}}),
            |a| {
                let path = a.get("repository").map(|p| paths(std::slice::from_ref(p))).transpose()?.unwrap_or_default();
                Ok([vec!["worktrees".into(), "--".into()], path].concat())
            },
        ),
        reading(
            "system_load",
            "What slows the computer",
            "Processor, memory, disk, network, battery and heat right now, and the apps that use most.",
            json!({}),
            |_| Ok(vec!["monitor".into()]),
        ),
        reading(
            "check_health",
            "Security and drive health",
            "Drive health, encryption, firewall and update settings. Sends nothing over the network.",
            json!({}),
            |_| Ok(vec!["health".into()]),
        ),
        reading(
            "what_next",
            "What's worth doing",
            "The few things most worth a person's attention now, most important first, each with the command to run.",
            json!({}),
            |_| Ok(vec!["next".into()]),
        ),
        reading(
            "cleanup_history",
            "Past cleanups",
            "The last cleanups, who made them, and which can be put back.",
            json!({}),
            |_| Ok(vec!["history".into()]),
        ),
        reading(
            "connected_phones",
            "Photos on a phone",
            "Phones and cameras connected by cable: how many large videos, screenshots and other photos each has, their size, and \
                whether originals can be deleted from it. Copying is `ballast phone copy`; deleting is for a person at a terminal.",
            json!({}),
            |_| Ok(vec!["phone".into()]),
        ),
        Tool {
            name: "clean",
            title: "Move to the Trash",
            description: "Moves items from list_cleanable to the Trash. Without confirm it only returns a preview. Set confirm only after \
                the person has seen the preview and agreed. Everything is checked again right before it moves.",
            properties: json!({
                "paths": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Paths exactly as list_cleanable returned them."},
                "confirm": {"type": "boolean", "description": "True to do it; a preview otherwise."},
            }),
            required: &["paths"],
            destructive: Some(true),
            command: |a| {
                let list = a
                    .get("paths")
                    .and_then(Value::as_array)
                    .filter(|l| !l.is_empty())
                    .ok_or("paths must be a list of paths.")?;
                let yes = if a.get("confirm") == Some(&Value::Bool(true)) { vec!["--yes".into()] } else { Vec::new() };
                Ok([vec!["clean".into()], yes, vec!["--".into()], paths(list)?].concat())
            },
        },
        Tool {
            name: "put_back",
            title: "Undo the last cleanup",
            description: "Moves what the clean tool last put in the Trash back where it was. Nothing is overwritten.",
            properties: json!({}),
            required: &[],
            destructive: Some(false),
            command: |_| Ok(vec!["undo".into()]),
        },
    ];
    // `system_data` has the Mac's.
    tools.retain(|t| t.name != "list_snapshots" || System::CURRENT != System::Mac);
    tools
}

fn number(arguments: &Arguments, name: &str, flag: &str) -> Line {
    match arguments.get(name) {
        None => Ok(Vec::new()),
        Some(value) => {
            let number = value.as_u64().ok_or_else(|| format!("{name} must be a whole number."))?;
            Ok(vec![flag.into(), number.to_string()])
        }
    }
}

/// One of `known`, as the option with the same name.
fn choice(arguments: &Arguments, name: &str, known: &[&str]) -> Line {
    match arguments.get(name) {
        None => Ok(Vec::new()),
        Some(value) => match value.as_str().filter(|v| known.contains(v)) {
            Some(value) => Ok(vec![format!("--{name}"), value.into()]),
            None => Err(format!("{name} must be one of: {}.", known.join(", "))),
        },
    }
}

fn paths(values: &[Value]) -> Line {
    let is_absolute =
        |p: &&str| *p == "~" || p.starts_with("~/") || p.starts_with('/') || std::path::Path::new(p).is_absolute();
    values
        .iter()
        .map(|v| v.as_str().filter(is_absolute).map(str::to_owned).ok_or_else(|| "Paths must be absolute.".to_owned()))
        .collect()
}

fn failure(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The answer to one message, or None when it needs none. `run` does a
/// command line and says what it printed and whether it worked. `previewed`
/// is what this conversation has seen a preview of: nothing else is cleaned.
fn reply(
    line: &str,
    previewed: &mut HashSet<String>,
    mut run: impl FnMut(Vec<String>) -> (String, bool),
) -> Option<Value> {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Some(failure(Value::Null, -32700, "That isn't JSON."));
    };
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        // Answers to requests; this server never sends any.
        let is_answer = message.get("result").is_some() || message.get("error").is_some();
        return (!is_answer).then(|| failure(Value::Null, -32600, "Expected one JSON-RPC request."));
    };
    let id = message.get("id").filter(|id| !id.is_null())?.clone();
    let parameter = |name: &str| message.get("params").and_then(|p| p.get(name));
    let result = |value: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": value}));
    match method {
        "initialize" => {
            let asked = parameter("protocolVersion").and_then(Value::as_str).filter(|v| VERSIONS.contains(v));
            result(json!({
                "protocolVersion": asked.unwrap_or(VERSIONS[0]),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "ballast", "title": "Ballast", "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => result(json!({})),
        "tools/list" => {
            let describe = |t: Tool| {
                json!({
                    "name": t.name, "title": t.title, "description": t.description,
                    "inputSchema": {"type": "object", "properties": t.properties, "required": t.required, "additionalProperties": false},
                    "annotations": {
                        "readOnlyHint": t.destructive.is_none(), "destructiveHint": t.destructive.unwrap_or(false), "openWorldHint": false,
                    },
                })
            };
            result(json!({"tools": tools().into_iter().map(describe).collect::<Vec<_>>()}))
        }
        "tools/call" => {
            let name = parameter("name").and_then(Value::as_str);
            let Some(tool) = tools().into_iter().find(|t| Some(t.name) == name) else {
                return Some(failure(id, -32602, "Unknown tool."));
            };
            let empty = Arguments::new();
            let arguments = parameter("arguments").and_then(Value::as_object).unwrap_or(&empty);
            let (text, succeeded) = match (tool.command)(arguments) {
                Ok(line) if tool.name == "clean" => {
                    let paths: Vec<String> = line.iter().skip_while(|l| *l != "--").skip(1).cloned().collect();
                    let is_confirmed = line.iter().take_while(|l| *l != "--").any(|l| l == "--yes");
                    if is_confirmed && !paths.iter().all(|p| previewed.contains(p)) {
                        ("Nothing was changed: these haven't been previewed yet. Call clean without confirm, show the person what it returns, and confirm once they agree.".into(), false)
                    } else {
                        let result = run(line);
                        for path in paths {
                            // Each preview is good for one cleanup.
                            if is_confirmed {
                                previewed.remove(&path);
                            } else if result.1 {
                                previewed.insert(path);
                            }
                        }
                        result
                    }
                }
                Ok(line) => run(line),
                Err(problem) => (problem, false),
            };
            result(json!({"content": [{"type": "text", "text": text}], "isError": !succeeded}))
        }
        _ => Some(failure(id, -32601, &format!("Unknown method {method}."))),
    }
}

/// Until stdin closes. One call at a time: cleaning and scanning must not
/// overlap anyway.
pub fn serve() -> Result<()> {
    let mut out = std::io::stdout();
    let mut previewed = HashSet::new();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(answer) = reply(&line, &mut previewed, run_self) {
            writeln!(out, "{answer}")?;
            out.flush()?;
        }
    }
    Ok(())
}

fn run_self(line: Vec<String>) -> (String, bool) {
    let run = || {
        let mut command = std::process::Command::new(std::env::current_exe()?);
        // First after the command: whatever follows `--` is a path.
        command.arg(&line[0]).arg("--json").args(&line[1..]);
        command.stdin(Stdio::null()).stderr(Stdio::null()).output()
    };
    match run() {
        Ok(output) => (String::from_utf8_lossy(&output.stdout).trim().to_owned(), output.status.success()),
        Err(error) => (format!("Ballast couldn't run: {error}"), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(message: &str) -> (Option<Value>, Option<Vec<String>>) {
        let mut ran = None;
        let mut previewed = HashSet::from(["/a", "C:/a"].map(String::from));
        let answer = reply(message, &mut previewed, |line| {
            ran = Some(line);
            ("{}".into(), true)
        });
        (answer, ran)
    }

    fn call(tool: &str, arguments: &str) -> (Value, Option<Vec<String>>) {
        let message = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{tool}","arguments":{arguments}}}}}"#
        );
        let (answer, ran) = send(&message);
        (answer.unwrap(), ran)
    }

    #[test]
    fn shakes_hands_and_refuses_politely() {
        let known =
            send(r#"{"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#)
                .0
                .unwrap();
        assert_eq!((&known["id"], &known["result"]["protocolVersion"]), (&json!("a"), &json!("2025-06-18")));
        let unknown =
            send(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#)
                .0
                .unwrap();
        assert_eq!(unknown["result"]["protocolVersion"], VERSIONS[0]);
        assert!(send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).0.is_none());
        assert_eq!(send(r#"{"jsonrpc":"2.0","id":2,"method":"resources/list"}"#).0.unwrap()["error"]["code"], -32601);
        assert_eq!(send("not json").0.unwrap()["error"]["code"], -32700);
        assert_eq!(call("empty_trash", "{}").0["error"]["code"], -32602);
    }

    #[test]
    fn tools_say_whether_they_change_anything() {
        let answer = send(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).0.unwrap();
        let tools = answer["result"]["tools"].as_array().unwrap();
        let hint =
            |name: &str, hint: &str| tools.iter().find(|t| t["name"] == name).unwrap()["annotations"][hint].as_bool();
        assert_eq!(hint("list_cleanable", "readOnlyHint"), Some(true));
        assert_eq!((hint("clean", "readOnlyHint"), hint("clean", "destructiveHint")), (Some(false), Some(true)));
    }

    /// Every reading tool works with nothing or only text, and none reaches a
    /// command or an option that changes or sends anything.
    #[test]
    fn reading_tools_only_read() {
        let words = [
            "copy",
            "delete",
            "--then-delete",
            "clean",
            "undo",
            "put-back",
            "uninstall",
            "auto-clean",
            "settings",
            "--review",
            "--quit",
            "--forget",
            "remove",
        ];
        for tool in tools().into_iter().filter(|t| t.destructive.is_none()) {
            let arguments = json!({"text": "--review", "path": if cfg!(windows) { "C:/a" } else { "/a" }});
            let line = (tool.command)(arguments.as_object().unwrap()).unwrap();
            let options = line.iter().take_while(|word| *word != "--");
            assert!(options.clone().all(|w| !words.contains(&w.as_str()) && !w.starts_with("--send")), "{line:?}");
        }
        assert_eq!(
            call("largest_files", r#"{"kind":"vm","min_mb":5}"#).1.unwrap(),
            ["large", "--min", "5", "--kind", "vm"]
        );
        for (tool, bad) in
            [("largest_files", r#"{"kind":"--drive"}"#), ("what_grew", r#"{"since":1}"#), ("find_folders", "{}")]
        {
            assert!(call(tool, bad).1.is_none(), "{tool}");
        }
    }

    #[test]
    fn nothing_is_cleaned_without_a_preview() {
        let mut previewed = HashSet::new();
        let path = if cfg!(windows) { "C:/x" } else { "/x" };
        let mut clean = |confirm: bool| {
            let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "clean", "arguments": {"paths": [path], "confirm": confirm}}});
            let mut ran = false;
            reply(&message.to_string(), &mut previewed, |_| {
                ran = true;
                ("{}".into(), true)
            });
            ran
        };
        assert!(!clean(true), "nobody saw a preview");
        assert!(clean(false) && clean(true));
        assert!(!clean(true), "one preview, one cleanup");
    }

    #[test]
    fn cleaning_needs_a_clear_yes_and_paths_stay_paths() {
        let root = if cfg!(windows) { "C:/a" } else { "/a" };
        let ran = |confirm: &str| call("clean", &format!(r#"{{"paths":["{root}"]{confirm}}}"#)).1.unwrap();
        for not_quite in ["", r#","confirm":false"#, r#","confirm":"true""#] {
            assert_eq!(ran(not_quite), ["clean", "--", root]);
        }
        assert_eq!(ran(r#","confirm":true"#), ["clean", "--yes", "--", root]);
        for bad in [r#"["--yes"]"#, r#"["a"]"#, "[]", r#""/a""#, "[1]"] {
            let (answer, ran) = call("clean", &format!(r#"{{"paths":{bad}}}"#));
            assert!(ran.is_none() && answer["result"]["isError"] == true, "{bad}");
        }
        assert!(call("explain_path", "{}").1.is_none());
        assert_eq!(
            call("folder_sizes", r#"{"path":"~/x","limit":3}"#).1.unwrap(),
            ["folder", "--limit", "3", "--", "~/x"]
        );
    }
}

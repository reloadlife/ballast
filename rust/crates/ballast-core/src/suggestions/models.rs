//! AI models one by one, so one can go without the others: Ollama, Hugging
//! Face, LM Studio and MLX.

use std::time::Duration;

use super::{Context, found};
use crate::catalog::{Category, CleanAction, Found, Target, shell_quote};
use crate::command::{Run, environment};
use crate::docker::parse_size;
use crate::paths::{self, join};
use crate::system::System;

const FLOOR: i64 = 100 << 20;

#[derive(Debug, PartialEq)]
pub(super) struct Ollama {
    pub name: String,
    pub bytes: i64,
}

pub(super) fn source(context: &Context) -> Vec<Found> {
    let mut roots = vec![context.at(".ollama/models")];
    if context.system == System::Linux {
        // Where its service keeps them.
        roots.push("/usr/share/ollama/.ollama/models".into());
    }
    let root = roots.iter().find(|r| context.live_tools && paths::exists(r));
    let models = if root.is_some() { ollama_models() } else { Vec::new() };
    find(context, root.unwrap_or(&roots[0]), &models, FLOOR)
}

pub(super) fn find(context: &Context, ollama: &str, models: &[Ollama], floor: i64) -> Vec<Found> {
    let mut all = Vec::new();
    for model in models.iter().filter(|m| m.bytes >= floor) {
        // Models share layers, which only Ollama can keep track of. Its
        // manifest gives each a path of its own to be known by.
        let path = format!("{ollama}/manifests/{}", model.name.replace(':', "/"));
        let name = if context.system == System::Windows { model.name.clone() } else { shell_quote(&model.name) };
        let action = CleanAction::Command(format!("ollama rm {name}"));
        let target = Target::new(format!("Ollama model: {}", model.name), path, Category::Developer, Some(action));
        all.push(Found::new(target, model.bytes));
    }
    let reader = context.reader;
    let mut add = |name: String, folder: &str, row: &crate::index::DirRow| {
        if row.total >= floor {
            all.push(found(name, join(folder, &row.name), Category::Developer, CleanAction::Remove, row));
        }
    };
    let hub = context.at(".cache/huggingface/hub");
    for row in reader.subfolders(&hub) {
        let kind = if row.name.starts_with("models--") {
            "model"
        } else if row.name.starts_with("datasets--") {
            "dataset"
        } else {
            continue;
        };
        add(format!("Hugging Face {kind}: {}", readable_name(&row.name)), &hub, &row);
    }
    for root in [".lmstudio/models", ".cache/lm-studio/models"] {
        let root = context.at(root);
        for owner in reader.subfolders(&root).iter().filter(|o| !o.name.starts_with('.')) {
            let folder = join(&root, &owner.name);
            for row in reader.subfolders(&folder) {
                add(format!("LM Studio model: {}/{}", owner.name, row.name), &folder, &row);
            }
        }
    }
    let mlx = context.at(".cache/mlx");
    for row in reader.subfolders(&mlx) {
        add(format!("MLX model: {}", row.name), &mlx, &row);
    }
    all
}

/// "models--meta-llama--Llama-3.1-8B" → "meta-llama/Llama-3.1-8B".
pub(super) fn readable_name(folder: &str) -> String {
    let name = folder.strip_prefix("models--").or_else(|| folder.strip_prefix("datasets--"));
    name.unwrap_or(folder).replace("--", "/")
}

fn ollama_models() -> Vec<Ollama> {
    // `ollama rm` would remove them there, too.
    if !std::env::var("OLLAMA_HOST").map_or(true, |host| is_this_computer(&host)) {
        return Vec::new();
    }
    let Some(ollama) = environment::find("ollama") else { return Vec::new() };
    match Run::new(ollama, ["list"]).timeout(Duration::from_secs(4)).limit(1 << 20).output() {
        Ok(output) if output.succeeded() => parse_list(&output.text()),
        _ => Vec::new(),
    }
}

/// "127.0.0.1:11434", "http://localhost", ":11434", "[::1]"…
pub(super) fn is_this_computer(host: &str) -> bool {
    let host = host.trim();
    let host = host.split_once("://").map_or(host, |(_, rest)| rest).split('/').next().unwrap_or("");
    let host = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None if host.matches(':').count() == 1 => host.split(':').next().unwrap_or(""),
        None => host,
    };
    matches!(host, "" | "localhost" | "0.0.0.0" | "::1" | "::")
        || host.parse::<std::net::Ipv4Addr>().is_ok_and(|a| a.is_loopback())
}

/// The table `ollama list` prints: NAME, ID, SIZE ("4.7 GB"), MODIFIED.
pub(super) fn parse_list(output: &str) -> Vec<Ollama> {
    let row = |line: &str| {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let [name, _, size, unit, ..] = parts.as_slice() else { return None };
        let bytes = parse_size(&format!("{size}{unit}")).or_else(|| parse_size(size)).filter(|b| *b > 0)?;
        is_plain(name).then(|| Ollama { name: (*name).to_owned(), bytes })
    };
    let mut models: Vec<Ollama> = output.lines().skip(1).filter_map(row).collect();
    models.sort_by_key(|m| std::cmp::Reverse(m.bytes));
    models
}

/// Its name goes on a command line, so nothing a shell or `ollama` itself
/// could read as something else.
fn is_plain(name: &str) -> bool {
    !name.starts_with('-') && name.chars().all(|c| c.is_alphanumeric() || "._-:/@".contains(c))
}

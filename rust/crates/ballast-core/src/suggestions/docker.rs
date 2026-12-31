//! Docker's build cache and unused images, by the engine's own figures.
//! Volumes hold databases and other data, and are never offered.

use std::time::Duration;

use super::Context;
use crate::catalog::{Category, CleanAction, DOCKER_BUILDER_PRUNE, DOCKER_IMAGE_PRUNE, Found, Target};
use crate::docker::{self, Usage};
use crate::paths::{self, join};
use crate::system::System;

const FLOOR: i64 = 50 << 20;

pub(super) fn source(context: &Context) -> Vec<Found> {
    if !context.live_tools {
        return Vec::new();
    }
    find(context, &docker::usage(Duration::from_secs(3)), FLOOR)
}

pub(super) fn find(context: &Context, usage: &[Usage], floor: i64) -> Vec<Found> {
    let settings = context.at(".docker");
    let builds = Some(join(&settings, "buildx")).filter(|p| paths::exists(p)).unwrap_or_else(|| settings.clone());
    let engines: Vec<String> = match context.system {
        System::Mac => [
            "Library/Group Containers/HUAQ24HBR6.dev.orbstack",
            "Library/Containers/com.docker.docker",
            ".colima",
            "Library/Application Support/rancher-desktop/lima",
        ]
        .map(|p| context.at(p))
        .into(),
        System::Linux => vec!["/var/lib/docker".into(), context.at(".local/share/docker")],
        System::Windows => vec![context.at("AppData/Local/Docker")],
    };
    let engine = engines.into_iter().find(|p| paths::exists(p)).unwrap_or(settings);
    let row = |item: &Usage| {
        let (name, path, category, command, bytes) = match item.kind.to_lowercase().as_str() {
            "build cache" => (
                "Docker & Buildx build cache",
                builds.clone(),
                Category::Caches,
                DOCKER_BUILDER_PRUNE,
                item.reclaimable.max(item.bytes),
            ),
            // The images have no folder of their own; this one stands for them.
            "images" => (
                "Docker unused images",
                join(&engine, "unused-images"),
                Category::Developer,
                DOCKER_IMAGE_PRUNE,
                item.reclaimable,
            ),
            _ => return None,
        };
        let target = Target::new(name, path, category, Some(CleanAction::Command(command.into())));
        (bytes >= floor).then(|| Found::new(target, bytes))
    };
    usage.iter().filter_map(row).collect()
}

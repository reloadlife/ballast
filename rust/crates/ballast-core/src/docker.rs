//! Docker, through its own command.

use std::time::Duration;

use crate::command::{Run, environment};

/// Whether `docker` talks to this computer. A cleanup must never reach a
/// server someone's context points to.
pub fn is_local_context() -> bool {
    let Some(docker) = environment::find("docker") else { return true };
    let run = Run::new(docker, ["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"]);
    match run.timeout(Duration::from_secs(5)).output() {
        Ok(output) if output.succeeded() => is_local_endpoint(&output.text()),
        _ => std::env::var("DOCKER_HOST").map_or(true, |host| is_local_endpoint(&host)),
    }
}

pub fn is_local_endpoint(host: &str) -> bool {
    let host = host.trim().to_lowercase();
    host.is_empty() || host.starts_with("unix://") || host.starts_with("npipe://")
}

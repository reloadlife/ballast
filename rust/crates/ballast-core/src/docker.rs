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

/// One line of `docker system df`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    pub kind: String,
    pub bytes: i64,
    pub reclaimable: i64,
}

/// What the running engine says it uses. Empty when Docker isn't installed,
/// isn't running or is somewhere else. The engine measures its volumes to
/// answer, so only ask when someone wants to know.
pub fn usage(timeout: Duration) -> Vec<Usage> {
    let Some(docker) = environment::find("docker").filter(|_| is_local_context()) else { return Vec::new() };
    match Run::new(docker, ["system", "df", "--format", "{{json .}}"]).timeout(timeout).limit(1 << 20).output() {
        Ok(output) if output.succeeded() => parse_usage(&output.text()),
        _ => Vec::new(),
    }
}

/// One JSON object per line.
pub fn parse_usage(output: &str) -> Vec<Usage> {
    let row = |line: &str| {
        let row: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
        let bytes = |key: &str| row.get(key).and_then(|v| v.as_str()).and_then(parse_size).unwrap_or(0);
        Some(Usage {
            kind: row.get("Type")?.as_str()?.to_owned(),
            bytes: bytes("Size"),
            reclaimable: bytes("Reclaimable"),
        })
    };
    output.lines().filter_map(row).collect()
}

/// "4.2GB (78%)", "812.5MB", "12.3kB", "0B", as Docker and Ollama write them.
pub fn parse_size(text: &str) -> Option<i64> {
    const UNITS: [(&str, f64); 9] = [
        ("TIB", (1u64 << 40) as f64),
        ("GIB", (1u64 << 30) as f64),
        ("MIB", (1u64 << 20) as f64),
        ("KIB", 1024.0),
        ("TB", 1e12),
        ("GB", 1e9),
        ("MB", 1e6),
        ("KB", 1e3),
        ("B", 1.0),
    ];
    let text = text.split('(').next()?.trim().to_uppercase();
    let (number, scale) = UNITS.iter().find_map(|(unit, scale)| Some((text.strip_suffix(unit)?, scale)))?;
    let number: f64 = number.trim().parse().ok()?;
    (number.is_finite() && number >= 0.0).then(|| (number * scale).round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_docker_prints() {
        for (text, bytes) in [
            ("4.2GB (75%)", Some(4_200_000_000)),
            ("812.5MB", Some(812_500_000)),
            ("12.3kB", Some(12_300)),
            ("0B", Some(0)),
            ("1.5GiB", Some(1_610_612_736)),
            ("4.7 GB", Some(4_700_000_000)),
            ("-1GB", None),
            ("INFB", None),
            ("", None),
            ("many", None),
        ] {
            assert_eq!(parse_size(text), bytes, "{text}");
        }
        let usage = parse_usage(
            "warning\n{\"Type\":\"Images\",\"Size\":\"5GB\",\"Reclaimable\":\"4GB (80%)\"}\n{\"Size\":\"1GB\"}\n",
        );
        assert_eq!(usage, [Usage { kind: "Images".into(), bytes: 5_000_000_000, reclaimable: 4_000_000_000 }]);
    }
}

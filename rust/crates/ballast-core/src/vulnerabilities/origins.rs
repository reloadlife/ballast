//! Where packages come from on this account. A private package's name is
//! nobody else's business, and what isn't clearly public counts as private.

use crate::paths::{self, join};
use crate::system::glob;

/// Whether `url` is on one of these hosts, not just spelled like it.
pub(super) fn is_on(url: &str, hosts: &[&str]) -> bool {
    let rest = url.trim().trim_matches(['"', '\'']).strip_prefix("https://");
    rest.is_some_and(|rest| hosts.contains(&rest.split(['/', '?', '#']).next().unwrap_or("")))
}

pub(super) const NPM: [&str; 2] = ["registry.npmjs.org", "registry.yarnpkg.com"];
pub(super) const PYPI: [&str; 1] = ["pypi.org"];
pub(super) const RUBYGEMS: [&str; 1] = ["rubygems.org"];

/// Hosts anyone can read Go modules from. A private repository on one is
/// told by GOPRIVATE, without which Go itself asks its public servers.
const GO_HOSTS: [&str; 27] = [
    "bitbucket.org",
    "cloud.google.com",
    "codeberg.org",
    "dario.cat",
    "filippo.io",
    "git.sr.ht",
    "github.com",
    "gitlab.com",
    "go.etcd.io",
    "go.mongodb.org",
    "go.opentelemetry.io",
    "go.uber.org",
    "golang.org",
    "golang.zx2c4.com",
    "gonum.org",
    "google.golang.org",
    "gopkg.in",
    "gorm.io",
    "gotest.tools",
    "honnef.co",
    "k8s.io",
    "modernc.org",
    "mvdan.cc",
    "nhooyr.io",
    "oras.land",
    "rsc.io",
    "sigs.k8s.io",
];

/// What this account's settings say about registries of someone's own.
#[derive(Debug, Default, Clone)]
pub(super) struct Origins {
    /// npm's own registry isn't the one in use.
    pub npm: bool,
    /// "@acme": from a registry of their own.
    pub npm_scopes: Vec<String>,
    pub python: bool,
    pub ruby: bool,
    pub cargo: bool,
    pub go: bool,
    /// GOPRIVATE and the like.
    pub go_patterns: Vec<String>,
}

type Variable<'a> = &'a dyn Fn(&str) -> Option<String>;

impl Origins {
    pub fn read(home: &str, prefixes: &[String], variable: Variable) -> Self {
        let file = |path: &str| std::fs::read_to_string(paths::native(path)).unwrap_or_default();
        let at_home = |names: &[&str]| -> String { names.iter().map(|n| file(&join(home, n)) + "\n").collect() };
        let set =
            |names: &[&str]| names.iter().filter_map(|n| variable(n)).filter(|v| !v.is_empty()).collect::<Vec<_>>();
        let mut origins = Self::default();

        let mut npmrc = at_home(&[".npmrc"]);
        prefixes.iter().for_each(|p| npmrc += &(file(&join(p, "etc/npmrc")) + "\n"));
        for (name, value) in npmrc.lines().filter_map(|l| l.split_once('=')) {
            match name.trim() {
                "registry" => origins.npm |= !is_on(value, &NPM),
                name => origins.npm_scopes.extend(
                    name.strip_suffix(":registry")
                        .filter(|s| s.starts_with('@') && !is_on(value, &NPM))
                        .map(str::to_owned),
                ),
            }
        }
        origins.npm |= set(&["npm_config_registry", "NPM_CONFIG_REGISTRY"]).iter().any(|v| !is_on(v, &NPM));
        origins.npm |= at_home(&[".bunfig.toml"]).contains("registry");

        let python = at_home(&[
            ".config/pip/pip.conf",
            ".pip/pip.conf",
            "Library/Application Support/pip/pip.conf",
            "AppData/Roaming/pip/pip.ini",
            ".config/uv/uv.toml",
            "AppData/Roaming/uv/uv.toml",
        ]) + &file("/etc/pip.conf")
            + "\n"
            + &file("/etc/uv/uv.toml");
        origins.python = python.lines().any(|line| {
            let (name, value) = line.split_once('=').unwrap_or((line, ""));
            let name = name.trim().replace('_', "-");
            name == "[[index]]"
                || name == "index"
                || (["index-url", "extra-index-url", "find-links"].contains(&name.as_str()) && !is_on(value, &PYPI))
        }) || set(&[
            "PIP_INDEX_URL",
            "PIP_EXTRA_INDEX_URL",
            "PIP_FIND_LINKS",
            "UV_INDEX",
            "UV_DEFAULT_INDEX",
            "UV_INDEX_URL",
            "UV_EXTRA_INDEX_URL",
            "UV_FIND_LINKS",
        ])
        .iter()
        .any(|v| !is_on(v, &PYPI));

        let gemrc = at_home(&[".gemrc", ".config/gem/gemrc"]);
        let sources = gemrc.split_whitespace().map(|w| w.trim_matches(['"', '\'', ',', '[', ']']));
        origins.ruby = sources.filter(|w| w.contains("://")).any(|w| !is_on(w, &RUBYGEMS));
        origins.cargo = at_home(&[".cargo/config.toml", ".cargo/config"]).contains("replace-with");

        let go = at_home(&[".config/go/env", "Library/Application Support/go/env", "AppData/Roaming/go/env"]);
        let go = |name: &str| {
            let saved = go.lines().filter_map(|l| l.split_once('=')).filter(|(n, _)| n.trim() == name);
            // The variable wins over the file; for privacy both count.
            saved.map(|(_, v)| v.trim().to_owned()).chain(variable(name)).filter(|v| !v.is_empty()).collect::<Vec<_>>()
        };
        for value in ["GOPRIVATE", "GONOPROXY", "GONOSUMDB"].into_iter().flat_map(&go) {
            origins.go_patterns.extend(value.split(',').map(|p| p.trim().trim_end_matches('/').to_owned()));
        }
        origins.go_patterns.retain(|p| !p.is_empty() && p != "none");
        let is_usual = |proxy: &str| matches!(proxy, "" | "direct" | "off") || is_on(proxy, &["proxy.golang.org"]);
        origins.go = go("GOSUMDB").iter().any(|v| v == "off")
            || go("GOPROXY").iter().any(|v| v.split([',', '|']).any(|p| !is_usual(p.trim())));
        origins
    }

    pub fn is_public_npm(&self, name: &str) -> bool {
        let scope = name.split_once('/').map(|(scope, _)| scope);
        !self.npm && !self.npm_scopes.iter().any(|s| Some(s.as_str()) == scope)
    }

    pub fn is_public_go(&self, module: &str) -> bool {
        let parts: Vec<&str> = module.split('/').collect();
        // As Go matches them: a pattern for the first parts of the path.
        let is_private = |pattern: &String| {
            let pattern: Vec<&str> = pattern.split('/').collect();
            pattern.len() <= parts.len() && pattern.iter().zip(&parts).all(|(p, part)| glob(p, part, true))
        };
        !self.go && GO_HOSTS.contains(&parts[0]) && !self.go_patterns.iter().any(is_private)
    }
}

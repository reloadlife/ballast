//! Build output that comes back on its own. Each kind is recognized by its
//! folder name *and* a marker file that proves it, never by name alone:
//! `target` is only a Rust target next to a Cargo.toml.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::index::{DirRow, IndexDb};
use crate::paths::{self, join};
use crate::{Result, index};

struct Facts {
    key: &'static str,
    /// Folder names this kind can have.
    names: &'static [&'static str],
    /// The folder it lives in, for kinds one level down inside a project
    /// (Carthage/Build). Only the inner folder is build output:
    /// .wrangler/state holds local databases.
    container: Option<&'static str>,
    title: &'static str,
    /// How the folder comes back after it's gone.
    rebuild: &'static str,
}

macro_rules! kinds {
    ($($kind:ident $key:literal: $names:expr, $container:expr, $title:literal, $rebuild:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum ArtifactKind { $($kind),* }

        impl ArtifactKind {
            pub const ALL: &[Self] = &[$(Self::$kind),*];

            const fn facts(self) -> &'static Facts {
                match self {
                    $(Self::$kind => &Facts { key: $key, names: $names, container: $container, title: $title, rebuild: $rebuild },)*
                }
            }
        }
    };
}

kinds! {
    NodeModules "nodeModules": &["node_modules"], None, "Node modules", "npm / pnpm / bun install";
    Next "next": &[".next"], None, "Next.js builds", "the next dev or build";
    Nuxt "nuxt": &[".nuxt"], None, "Nuxt builds", "the next dev or build";
    SvelteKit "svelteKit": &[".svelte-kit"], None, "SvelteKit builds", "the next dev or build";
    Angular "angular": &[".angular"], None, "Angular caches", "the next dev or build";
    Turbo "turbo": &[".turbo"], None, "Turborepo caches", "the next dev or build";
    Parcel "parcel": &[".parcel-cache"], None, "Parcel caches", "the next dev or build";
    Nx "nx": &[".nx"], None, "Nx caches", "the next Nx task";
    Astro "astro": &[".astro"], None, "Astro generated files", "the next dev or build";
    Docusaurus "docusaurus": &[".docusaurus"], None, "Docusaurus builds", "the next dev or build";
    Expo "expo": &[".expo"], None, "Expo caches", "the next expo start";
    VercelOutput "vercelOutput": &["output"], Some(".vercel"), "Vercel build output", "vercel build";
    Wrangler "wrangler": &["tmp"], Some(".wrangler"), "Wrangler bundles", "the next wrangler dev or deploy";
    Coverage "coverage": &["coverage"], None, "Test coverage reports", "the next test run with coverage";
    JsBuild "jsBuild": &["dist", "build", "out"], None, "JavaScript build output", "the next build";
    Nitro "nitro": &[".output"], None, "Nuxt & Nitro server output", "the next build";
    Storybook "storybook": &["storybook-static"], None, "Storybook builds", "build-storybook";
    ComposerVendor "composerVendor": &["vendor"], None, "Composer packages", "composer install";
    Vite "vite": &[".vite"], None, "Vite caches", "the next Vite dev or build";
    ReactRouter "reactRouter": &[".react-router"], None, "React Router builds", "the next React Router dev or build";
    OpenNext "openNext": &[".open-next"], None, "OpenNext builds", "the next OpenNext build";
    RustTarget "rustTarget": &["target"], None, "Rust targets", "cargo build";
    MavenTarget "mavenTarget": &["target"], None, "Maven targets", "mvn package";
    GradleBuild "gradleBuild": &["build"], None, "Gradle builds", "the next Gradle build";
    GradleCache "gradleCache": &[".gradle"], None, "Gradle project caches", "the next Gradle build";
    AndroidCxx "androidCxx": &[".cxx"], None, "Android native builds", "the next Gradle build";
    PythonVenv "pythonVenv": &[".venv", "venv"], None, "Python virtualenvs", "recreating the venv and reinstalling";
    PythonCache "pythonCache": &["__pycache__"], None, "Python bytecode", "running the code again";
    PythonToolCache "pythonToolCache": &[".pytest_cache", ".mypy_cache", ".ruff_cache"], None, "pytest, mypy & Ruff caches", "the next test, type check or lint";
    Tox "tox": &[".tox"], None, "tox environments", "the next tox run";
    Hypothesis "hypothesis": &[".hypothesis"], None, "Hypothesis test caches", "the next Hypothesis test run";
    SwiftBuild "swiftBuild": &[".build"], None, "Swift package builds", "swift build";
    Pods "pods": &["Pods"], None, "CocoaPods", "pod install";
    CarthageBuild "carthageBuild": &["Build"], Some("Carthage"), "Carthage builds", "carthage build";
    DartTool "dartTool": &[".dart_tool"], None, "Dart & Flutter tools", "flutter pub get";
    FlutterBuild "flutterBuild": &["build"], None, "Flutter & Dart builds", "flutter build or flutter run";
    ZigCache "zigCache": &[".zig-cache", "zig-cache"], None, "Zig caches", "zig build";
    Terraform "terraform": &[".terraform"], None, "Terraform providers", "terraform init";
    CmakeBuild "cmakeBuild": &["build", "cmake-build-debug", "cmake-build-release", "cmake-build-relwithdebinfo", "cmake-build-minsizerel"], None, "CMake builds", "cmake --build";
    Codegraph "codegraph": &[".codegraph"], None, "CodeGraph indexes", "codegraph index";
    Dotnet "dotnet": &["bin", "obj"], None, ".NET builds", "dotnet build";
    Elixir "elixir": &["_build", "deps"], None, "Elixir builds & deps", "mix deps.get and mix compile";
    Haskell "haskell": &[".stack-work", "dist-newstyle"], None, "Haskell builds", "stack build or cabal build";
}

/// Names to look up in the index. Kinds inside another folder are found
/// through that folder: there are thousands of `tmp`, but few `.wrangler`.
static INDEX_NAMES: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    ArtifactKind::ALL.iter().flat_map(|k| k.container().map(|c| vec![c]).unwrap_or(k.names().to_vec())).collect()
});

/// Inner folder names by the folder that holds them: ".wrangler" → ["tmp"].
static NESTED: LazyLock<HashMap<&str, &[&str]>> =
    LazyLock::new(|| ArtifactKind::ALL.iter().filter_map(|k| Some((k.container()?, k.names()))).collect());

/// Files beside a virtualenv that pin what goes in it.
const PYTHON_LOCKFILES: [&str; 7] =
    ["uv.lock", "poetry.lock", "Pipfile.lock", "pdm.lock", "pylock.toml", "conda-lock.yml", "requirements.lock"];

impl ArtifactKind {
    /// The name the settings and logs use.
    pub fn key(self) -> &'static str {
        self.facts().key
    }
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|k| k.key() == key)
    }
    pub fn names(self) -> &'static [&'static str] {
        self.facts().names
    }
    pub fn container(self) -> Option<&'static str> {
        self.facts().container
    }
    pub fn title(self) -> &'static str {
        self.facts().title
    }
    pub fn rebuild(self) -> &'static str {
        self.facts().rebuild
    }
    /// How many folders up the project is: 2 for Carthage/Build.
    pub fn depth(self) -> usize {
        1 + usize::from(self.container().is_some())
    }

    /// The kind of the folder at `path`, if it is confirmed build output.
    pub fn detect(path: &str) -> Option<Self> {
        let name = paths::name(path);
        let parent = paths::parent(path)?;
        let exists = |folder: &str, files: &[&str]| files.iter().any(|f| paths::exists(&join(folder, f)));
        let beside = |files: &[&str]| exists(parent, files);
        let inside = |files: &[&str]| exists(path, files);
        let beside_suffix =
            |suffixes: &[&str]| paths::names_in(parent).iter().any(|n| suffixes.iter().any(|s| n.ends_with(s)));
        // For folders inside another one: the holder's name, and a marker in
        // the project that holds it.
        let within = |container: &str, files: &[&str]| {
            paths::name(parent) == container && paths::parent(parent).is_some_and(|project| exists(project, files))
        };
        let package = || beside(&["package.json"]);
        let ignored = || git_ignores(path, paths::home());
        use ArtifactKind::*;
        let (kind, confirmed) = match name {
            "node_modules" => (NodeModules, package()),
            ".next" => (Next, beside(&["package.json", "next.config.js", "next.config.mjs", "next.config.ts"])),
            ".nuxt" => (Nuxt, beside(&["package.json", "nuxt.config.ts", "nuxt.config.js"])),
            ".svelte-kit" => (SvelteKit, beside(&["package.json", "svelte.config.js"])),
            ".angular" => (Angular, beside(&["angular.json"])),
            ".turbo" => (Turbo, beside(&["package.json", "turbo.json"])),
            ".parcel-cache" => (Parcel, package()),
            ".nx" => (Nx, beside(&["nx.json"])),
            ".astro" => (
                Astro,
                beside(&[
                    "astro.config.mjs",
                    "astro.config.js",
                    "astro.config.ts",
                    "astro.config.mts",
                    "astro.config.cjs",
                ]),
            ),
            ".docusaurus" => (
                Docusaurus,
                beside(&[
                    "docusaurus.config.js",
                    "docusaurus.config.ts",
                    "docusaurus.config.mjs",
                    "docusaurus.config.mts",
                    "docusaurus.config.cjs",
                ]),
            ),
            ".expo" => (Expo, beside(&["app.json", "app.config.js", "app.config.ts"])),
            // `vercel build` or a framework's Vercel adapter: the project's
            // vercel.json, the link to the project, or the Build Output
            // API's own config.json.
            "output" => (
                VercelOutput,
                paths::name(parent) == ".vercel"
                    && (within(".vercel", &["vercel.json"]) || beside(&["project.json"]) || inside(&["config.json"])),
            ),
            "tmp" => (Wrangler, within(".wrangler", &["wrangler.toml", "wrangler.json", "wrangler.jsonc"])),
            // A common folder name: it has to hold a report too.
            "coverage" => {
                (Coverage, package() && inside(&["lcov.info", "lcov-report", "coverage-final.json", "clover.xml"]))
            }
            // Libraries sometimes commit dist/: only output Git ignores.
            "dist" | "out" => (JsBuild, package() && ignored()),
            ".output" => (Nitro, beside(&["package.json", "nuxt.config.ts", "nuxt.config.js", "nitro.config.ts"])),
            "storybook-static" => (Storybook, package() && ignored()),
            "vendor" => (ComposerVendor, beside(&["composer.json"]) && ignored()),
            ".vite" => (Vite, beside(&["package.json", "vite.config.ts", "vite.config.js", "vite.config.mjs"])),
            ".react-router" => (ReactRouter, package()),
            ".open-next" => (OpenNext, package()),
            "target" if beside(&["Cargo.toml"]) => (RustTarget, true),
            "target" => (MavenTarget, beside(&["pom.xml"])),
            "build" if beside(&["build.gradle", "build.gradle.kts"]) => (GradleBuild, true),
            "build" if beside(&["pubspec.yaml"]) => (FlutterBuild, true),
            "build" if beside(&["CMakeLists.txt"]) && (inside(&["CMakeCache.txt"]) || ignored()) => (CmakeBuild, true),
            "build" => (JsBuild, package() && ignored()),
            "cmake-build-debug" | "cmake-build-release" | "cmake-build-relwithdebinfo" | "cmake-build-minsizerel" => {
                (CmakeBuild, beside(&["CMakeLists.txt"]))
            }
            ".codegraph" => (Codegraph, inside(&["codegraph.db"]) || beside(&[".git"])),
            ".gradle" => {
                (GradleCache, beside(&["settings.gradle", "settings.gradle.kts", "build.gradle", "build.gradle.kts"]))
            }
            ".cxx" => (AndroidCxx, beside(&["build.gradle", "build.gradle.kts"])),
            ".venv" | "venv" => (PythonVenv, inside(&["pyvenv.cfg"])),
            "__pycache__" => (PythonCache, true),
            // Each tool tags its cache with a CACHEDIR.TAG, wherever it ran.
            ".pytest_cache" | ".mypy_cache" | ".ruff_cache" => (PythonToolCache, inside(&["CACHEDIR.TAG"])),
            ".tox" => (Tox, beside(&["tox.ini", "pyproject.toml", "setup.py", "setup.cfg"])),
            ".hypothesis" => {
                (Hypothesis, beside(&["pyproject.toml", "pytest.ini", "setup.py", "setup.cfg", "tox.ini"]))
            }
            ".build" => (SwiftBuild, beside(&["Package.swift"])),
            "Pods" => (Pods, beside(&["Podfile"])),
            "Build" => (CarthageBuild, within("Carthage", &["Cartfile", "Cartfile.resolved"])),
            ".dart_tool" => (DartTool, beside(&["pubspec.yaml"])),
            ".zig-cache" | "zig-cache" => (ZigCache, beside(&["build.zig"])),
            ".terraform" => (Terraform, beside_suffix(&[".tf"])),
            "bin" | "obj" => (Dotnet, beside_suffix(&[".csproj", ".fsproj", ".vbproj"])),
            "_build" | "deps" => (Elixir, beside(&["mix.exs"])),
            ".stack-work" => (Haskell, beside(&["stack.yaml", "package.yaml"]) || beside_suffix(&[".cabal"])),
            "dist-newstyle" => (Haskell, beside(&["cabal.project"]) || beside_suffix(&[".cabal"])),
            _ => return None,
        };
        confirmed.then_some(kind)
    }

    /// Why removing the folder at `path` could lose something the rebuild
    /// doesn't bring back. A caveat makes it something to tick rather than
    /// cleaned by default.
    pub fn caveat(self, path: &str) -> Option<&'static str> {
        match self {
            Self::PythonVenv => {
                let beside = paths::names_in(paths::parent(path)?);
                let pinned = beside.iter().any(|n| {
                    PYTHON_LOCKFILES.contains(&n.as_str()) || (n.starts_with("requirements") && n.ends_with(".txt"))
                });
                (!pinned).then_some("A Python virtualenv with no lockfile or requirements file beside it, so the exact packages in it may be hard to reinstall.")
            }
            Self::Pods => (!git_ignores(path, paths::home())).then_some("CocoaPods folder that Git doesn't ignore, so it may be checked in with the project. pod install brings it back, but committed or patched pods would show as changes."),
            Self::ComposerVendor => Some("Composer packages. composer install brings them back, but any package edited in place loses its changes."),
            Self::Elixir if paths::name(path) == "deps" => Some("Elixir dependencies. mix deps.get downloads them again, but any dependency edited in place loses its changes."),
            _ => None,
        }
    }
}

/// Whether a .gitignore between `path` and its repository's root ignores it:
/// by name anywhere ("dist", "**/dist"), by its path from that .gitignore
/// ("/dist", "apps/web/dist") or the end of it ("**/web/dist"), within 8
/// folders of the root. Wildcards aren't expanded. A rule that un-ignores it
/// ("!dist") wins, whatever its order.
pub fn git_ignores(path: &str, home: &str) -> bool {
    let name = paths::name(path);
    let mut relative = name.to_owned();
    let mut folder = paths::parent(path);
    let mut ignored = false;
    for _ in 0..8 {
        // A home-folder .gitignore is usually a global excludes file, and
        // nothing outside a repository is ignored by anything.
        let Some(at) = folder.filter(|f| *f != home && paths::parent(f).is_some()) else { return false };
        let text = std::fs::read_to_string(paths::native(&join(at, ".gitignore"))).unwrap_or_default();
        for line in text.lines() {
            let rule = line.trim();
            if rule.is_empty() || rule.starts_with('#') {
                continue;
            }
            let (negated, rule) = rule.strip_prefix('!').map_or((false, rule), |r| (true, r));
            let (any_depth, rule) = rule.strip_prefix("**/").map_or((false, rule), |r| (true, r));
            let rule = rule.strip_suffix('/').unwrap_or(rule);
            // A slash anywhere but the end ties the rule to this folder.
            let anchored = rule.contains('/');
            let rule = rule.strip_prefix('/').unwrap_or(rule);
            let end = relative.strip_suffix(rule).is_some_and(|start| start.ends_with('/'));
            if rule == relative || (!anchored && rule == name) || (any_depth && end) {
                if negated {
                    return false;
                }
                ignored = true;
            }
        }
        if paths::exists(&join(at, ".git")) {
            return ignored;
        }
        relative = format!("{}/{relative}", paths::name(at));
        folder = paths::parent(at);
    }
    false
}

/// What `xcodebuild -derivedDataPath DerivedData` leaves beside an Xcode
/// project or Swift package, with Xcode's own layout inside.
pub fn is_project_derived_data(path: &str) -> bool {
    let Some(parent) = paths::parent(path).filter(|_| paths::name(path) == "DerivedData") else { return false };
    let beside = paths::names_in(parent);
    beside.iter().any(|n| n.ends_with(".xcodeproj") || n.ends_with(".xcworkspace") || n == "Package.swift")
        && ["Build", "ModuleCache.noindex", "Index.noindex", "SourcePackages", "info.plist"]
            .iter()
            .any(|n| paths::exists(&join(path, n)))
}

/// Regenerable project build output of any sort.
pub fn is_project_artifact(path: &str) -> bool {
    ArtifactKind::detect(path).is_some() || is_project_derived_data(path)
}

/// One build folder on disk, as the index knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Artifact {
    /// Display path.
    pub path: String,
    pub kind: ArtifactKind,
    pub bytes: i64,
    /// Newest change anywhere in the project that holds it: the signal for
    /// "is this project still being worked on". 0 when unknown.
    pub project_newest: i64,
}

impl Artifact {
    /// The project's folder.
    pub fn project(&self) -> &str {
        (0..self.kind.depth()).fold(&self.path, |path, _| paths::parent(path).unwrap_or(path))
    }
}

/// Every confirmed build folder in the index, biggest first. Outermost
/// only: node_modules inside node_modules is counted by the outer one.
pub fn scan(db: &IndexDb) -> Result<Vec<Artifact>> {
    let mut rows: Vec<DirRow> = Vec::new();
    for row in db.rows_named(INDEX_NAMES.iter())? {
        match NESTED.get(row.name.as_str()) {
            None => rows.push(row),
            Some(inner) => {
                for name in *inner {
                    rows.extend(db.child(row.id, name)?);
                }
            }
        }
    }
    rows.retain(|r| r.total > 0 && r.err == 0);

    let mut tree = index::Ancestors::new(db);
    let mut found: Vec<(String, DirRow)> = Vec::with_capacity(rows.len());
    for row in rows {
        let path = tree.path(&row)?;
        if paths::is_exact(&path) {
            found.push((paths::display(&path), row));
        }
    }
    // A folder sorts before what's inside it, so most folders are ruled out
    // without looking at the disk for their markers.
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let mut kept: Vec<Artifact> = Vec::new();
    let mut kept_paths: HashSet<String> = HashSet::new();
    for (path, row) in found {
        let nested = std::iter::successors(paths::parent(&path), |p| paths::parent(p)).any(|p| kept_paths.contains(p));
        if nested {
            continue;
        }
        let Some(kind) = ArtifactKind::detect(&path) else { continue };
        let mut project = row.clone();
        for _ in 0..kind.depth() {
            if let Some(parent) = project.parent {
                project = tree.row(parent)?;
            }
        }
        kept_paths.insert(path.clone());
        kept.push(Artifact { path, kind, bytes: row.total, project_newest: project.newest });
    }
    kept.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Project(#[allow(dead_code)] tempfile::TempDir, String);

    impl Project {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = paths::canonical(&paths::from_native(dir.path()).unwrap());
            Self(dir, root)
        }
        fn write(&self, path: &str, text: &str) -> &Self {
            let path = paths::native(&join(&self.1, path));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
            self
        }
        fn kind(&self, path: &str) -> Option<ArtifactKind> {
            ArtifactKind::detect(&join(&self.1, path))
        }
    }

    #[test]
    fn keys_match_the_names_serde_writes() {
        for kind in ArtifactKind::ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.key());
            assert_eq!(ArtifactKind::from_key(kind.key()), Some(*kind));
        }
    }

    #[test]
    fn a_name_alone_is_never_enough() {
        let p = Project::new();
        for name in [
            "target",
            "node_modules",
            "build",
            "dist",
            "vendor",
            "bin",
            "Pods",
            ".venv",
            "coverage",
            "Carthage/Build",
            ".wrangler/tmp",
        ] {
            p.write(&format!("{name}/x"), "");
            assert_eq!(p.kind(name), None, "{name}");
        }
        p.write("Cargo.toml", "")
            .write("package.json", "")
            .write("App.csproj", "")
            .write(".venv/pyvenv.cfg", "")
            .write("Cartfile", "")
            .write("wrangler.toml", "");
        for (name, kind) in [
            ("target", ArtifactKind::RustTarget),
            ("node_modules", ArtifactKind::NodeModules),
            ("bin", ArtifactKind::Dotnet),
            (".venv", ArtifactKind::PythonVenv),
            ("Carthage/Build", ArtifactKind::CarthageBuild),
            (".wrangler/tmp", ArtifactKind::Wrangler),
        ] {
            assert_eq!(p.kind(name), Some(kind), "{name}");
        }
        // Not ignored by Git, so it may be committed.
        assert_eq!(p.kind("dist"), None);
        p.write(".git/HEAD", "").write(".gitignore", "dist/\n");
        assert_eq!(p.kind("dist"), Some(ArtifactKind::JsBuild));
        assert!(ArtifactKind::PythonVenv.caveat(&join(&p.1, ".venv")).is_some());
        p.write("requirements-dev.txt", "");
        assert!(ArtifactKind::PythonVenv.caveat(&join(&p.1, ".venv")).is_none());
    }

    #[test]
    fn reads_gitignore_rules() {
        for (rules, path, expected) in [
            ("dist", "a/dist", true),
            ("/dist", "a/dist", false),
            ("/dist", "dist", true),
            ("a/dist", "a/dist", true),
            ("**/a/dist/", "b/a/dist", true),
            ("dist\n!dist", "dist", false),
            ("# dist", "dist", false),
            ("dis", "dist", false),
            ("**/dist", "b/adist", false),
        ] {
            let p = Project::new();
            p.write(".git/HEAD", "").write(".gitignore", rules);
            assert_eq!(git_ignores(&join(&p.1, path), "/none"), expected, "{rules:?} {path}");
        }
        let p = Project::new();
        p.write(".gitignore", "dist");
        assert!(!git_ignores(&join(&p.1, "dist"), "/none"), "not a repository");
    }
}

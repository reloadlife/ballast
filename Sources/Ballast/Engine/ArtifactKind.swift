import Foundation

/// A kind of regenerable build output. Each kind is recognized by its folder
/// name *and* a marker file that proves it, never by name alone: `target` is
/// only a Rust target next to a Cargo.toml. The marker sits beside the
/// folder, inside it (a venv's pyvenv.cfg, a cache's CACHEDIR.TAG), or, for
/// folders that live inside another one (Carthage/Build), in the project
/// two levels up.
enum ArtifactKind: String, CaseIterable, Codable, Identifiable, Sendable {
    case nodeModules, next, nuxt, svelteKit, angular, turbo, parcel
    case nx, astro, docusaurus, expo, vercelOutput, wrangler, coverage
    case jsBuild, nitro, storybook, composerVendor, vite, reactRouter, openNext
    case rustTarget, mavenTarget, gradleBuild, gradleCache, androidCxx
    case pythonVenv, pythonCache, pythonToolCache, tox, hypothesis
    case swiftBuild, pods, carthageBuild, dartTool, flutterBuild, zigCache, terraform
    case cmakeBuild, codegraph
    case dotnet, elixir, haskell

    var id: String { rawValue }

    /// Folder names this kind can have; used to query the index.
    var folderNames: [String] {
        switch self {
        case .nodeModules: ["node_modules"]
        case .next: [".next"]
        case .nuxt: [".nuxt"]
        case .svelteKit: [".svelte-kit"]
        case .angular: [".angular"]
        case .turbo: [".turbo"]
        case .parcel: [".parcel-cache"]
        case .nx: [".nx"]
        case .astro: [".astro"]
        case .docusaurus: [".docusaurus"]
        case .expo: [".expo"]
        case .vercelOutput: ["output"]
        case .wrangler: ["tmp"]
        case .coverage: ["coverage"]
        case .jsBuild: ["dist", "build", "out"]
        case .nitro: [".output"]
        case .storybook: ["storybook-static"]
        case .composerVendor: ["vendor"]
        case .vite: [".vite"]
        case .reactRouter: [".react-router"]
        case .openNext: [".open-next"]
        case .rustTarget, .mavenTarget: ["target"]
        case .gradleBuild: ["build"]
        case .gradleCache: [".gradle"]
        case .androidCxx: [".cxx"]
        case .pythonVenv: [".venv", "venv"]
        case .pythonCache: ["__pycache__"]
        case .pythonToolCache: [".pytest_cache", ".mypy_cache", ".ruff_cache"]
        case .tox: [".tox"]
        case .hypothesis: [".hypothesis"]
        case .swiftBuild: [".build"]
        case .pods: ["Pods"]
        case .carthageBuild: ["Build"]
        case .dartTool: [".dart_tool"]
        case .flutterBuild: ["build"]
        case .zigCache: [".zig-cache", "zig-cache"]
        case .terraform: [".terraform"]
        case .cmakeBuild: ["build", "cmake-build-debug", "cmake-build-release", "cmake-build-relwithdebinfo", "cmake-build-minsizerel"]
        case .codegraph: [".codegraph"]
        case .dotnet: ["bin", "obj"]
        case .elixir: ["_build", "deps"]
        case .haskell: [".stack-work", "dist-newstyle"]
        }
    }

    /// The folder this kind lives in, for kinds one level down inside a
    /// project (Carthage/Build). Only the inner folder is build output:
    /// .wrangler/state holds local databases, .vercel/project.json the link
    /// to the project.
    var container: String? {
        switch self {
        case .carthageBuild: "Carthage"
        case .vercelOutput: ".vercel"
        case .wrangler: ".wrangler"
        default: nil
        }
    }

    /// Folder names as they appear in the project: "Carthage/Build".
    var displayNames: [String] {
        folderNames.map { name in container.map { "\($0)/\(name)" } ?? name }
    }

    var title: String {
        switch self {
        case .nodeModules: "Node modules"
        case .next: "Next.js builds"
        case .nuxt: "Nuxt builds"
        case .svelteKit: "SvelteKit builds"
        case .angular: "Angular caches"
        case .turbo: "Turborepo caches"
        case .parcel: "Parcel caches"
        case .nx: "Nx caches"
        case .astro: "Astro generated files"
        case .docusaurus: "Docusaurus builds"
        case .expo: "Expo caches"
        case .vercelOutput: "Vercel build output"
        case .wrangler: "Wrangler bundles"
        case .coverage: "Test coverage reports"
        case .jsBuild: "JavaScript build output"
        case .nitro: "Nuxt & Nitro server output"
        case .storybook: "Storybook builds"
        case .composerVendor: "Composer packages"
        case .vite: "Vite caches"
        case .reactRouter: "React Router builds"
        case .openNext: "OpenNext builds"
        case .rustTarget: "Rust targets"
        case .mavenTarget: "Maven targets"
        case .gradleBuild: "Gradle builds"
        case .gradleCache: "Gradle project caches"
        case .androidCxx: "Android native builds"
        case .pythonVenv: "Python virtualenvs"
        case .pythonCache: "Python bytecode"
        case .pythonToolCache: "pytest, mypy & Ruff caches"
        case .tox: "tox environments"
        case .hypothesis: "Hypothesis test caches"
        case .swiftBuild: "Swift package builds"
        case .pods: "CocoaPods"
        case .carthageBuild: "Carthage builds"
        case .dartTool: "Dart & Flutter tools"
        case .flutterBuild: "Flutter & Dart builds"
        case .zigCache: "Zig caches"
        case .terraform: "Terraform providers"
        case .cmakeBuild: "CMake builds"
        case .codegraph: "CodeGraph indexes"
        case .dotnet: ".NET builds"
        case .elixir: "Elixir builds & deps"
        case .haskell: "Haskell builds"
        }
    }

    /// How the folder comes back after it's gone.
    var rebuild: String {
        switch self {
        case .nodeModules: "npm / pnpm / bun install"
        case .next, .nuxt, .svelteKit, .angular, .turbo, .parcel, .astro, .docusaurus: "the next dev or build"
        case .nx: "the next Nx task"
        case .expo: "the next expo start"
        case .vercelOutput: "vercel build"
        case .wrangler: "the next wrangler dev or deploy"
        case .coverage: "the next test run with coverage"
        case .jsBuild, .nitro: "the next build"
        case .storybook: "build-storybook"
        case .composerVendor: "composer install"
        case .vite: "the next Vite dev or build"
        case .reactRouter: "the next React Router dev or build"
        case .openNext: "the next OpenNext build"
        case .rustTarget: "cargo build"
        case .mavenTarget: "mvn package"
        case .gradleBuild, .gradleCache, .androidCxx: "the next Gradle build"
        case .pythonVenv: "recreating the venv and reinstalling"
        case .pythonCache: "running the code again"
        case .pythonToolCache: "the next test, type check or lint"
        case .tox: "the next tox run"
        case .hypothesis: "the next Hypothesis test run"
        case .swiftBuild: "swift build"
        case .pods: "pod install"
        case .carthageBuild: "carthage build"
        case .dartTool: "flutter pub get"
        case .flutterBuild: "flutter build or flutter run"
        case .zigCache: "zig build"
        case .terraform: "terraform init"
        case .cmakeBuild: "cmake --build"
        case .codegraph: "codegraph index"
        case .dotnet: "dotnet build"
        case .elixir: "mix deps.get and mix compile"
        case .haskell: "stack build or cabal build"
        }
    }

    var symbol: String {
        switch self {
        case .nodeModules, .next, .nuxt, .svelteKit, .angular, .turbo, .parcel,
             .nx, .astro, .docusaurus, .expo, .vercelOutput, .jsBuild, .nitro, .storybook,
             .vite, .reactRouter, .openNext: "shippingbox"
        case .wrangler: "cloud"
        case .coverage: "checklist"
        case .rustTarget, .cmakeBuild: "gearshape.2"
        case .mavenTarget, .gradleBuild, .gradleCache, .androidCxx: "cup.and.saucer"
        case .pythonVenv, .pythonCache, .pythonToolCache, .tox, .hypothesis: "chevron.left.forwardslash.chevron.right"
        case .swiftBuild: "swift"
        case .pods, .carthageBuild: "apple.logo"
        case .dartTool, .flutterBuild: "bird"
        case .zigCache: "bolt"
        case .terraform: "cloud"
        case .codegraph: "point.3.connected.trianglepath.dotted"
        case .dotnet, .elixir, .haskell, .composerVendor: "curlybraces"
        }
    }

    /// How many folders up the project is: 2 for Carthage/Build.
    var depth: Int { container == nil ? 1 : 2 }

    static let allFolderNames: Set<String> = Set(allCases.flatMap(\.folderNames))

    /// Folder names to look up in the index. Kinds inside another folder
    /// are found through that folder: there are thousands of `tmp` folders,
    /// but only a few `.wrangler` ones.
    static let indexNames: Set<String> = Set(allCases.flatMap { $0.container.map { [$0] } ?? $0.folderNames })

    /// Inner folder names by the folder that holds them: ".wrangler" → ["tmp"].
    static let nestedNames: [String: [String]] = Dictionary(
        allCases.compactMap { kind in kind.container.map { ($0, kind.folderNames) } },
        uniquingKeysWith: +
    )

    /// The kind of `dir`, if it is confirmed build output.
    static func detect(_ dir: URL) -> ArtifactKind? {
        let name = dir.lastPathComponent
        guard allFolderNames.contains(name) else { return nil }
        let parent = dir.deletingLastPathComponent()
        let fm = FileManager.default
        func exists(_ url: URL, _ files: [String]) -> Bool {
            files.contains { fm.fileExists(atPath: url.appending(path: $0).path) }
        }
        func beside(_ files: String...) -> Bool { exists(parent, files) }
        func inside(_ files: String...) -> Bool { exists(dir, files) }
        /// A file with one of these extensions next to the folder: App.csproj.
        func besideSuffix(_ suffixes: String...) -> Bool {
            ((try? fm.contentsOfDirectory(atPath: parent.path)) ?? []).contains { file in
                suffixes.contains { file.hasSuffix($0) }
            }
        }
        /// For folders inside another one: the holder's name, and a marker
        /// in the project that holds it.
        func within(_ container: String, project files: String...) -> Bool {
            parent.lastPathComponent == container && exists(parent.deletingLastPathComponent(), files)
        }

        switch name {
        case "node_modules": return beside("package.json") ? .nodeModules : nil
        case ".next": return beside("package.json", "next.config.js", "next.config.mjs", "next.config.ts") ? .next : nil
        case ".nuxt": return beside("package.json", "nuxt.config.ts", "nuxt.config.js") ? .nuxt : nil
        case ".svelte-kit": return beside("package.json", "svelte.config.js") ? .svelteKit : nil
        case ".angular": return beside("angular.json") ? .angular : nil
        case ".turbo": return beside("package.json", "turbo.json") ? .turbo : nil
        case ".parcel-cache": return beside("package.json") ? .parcel : nil
        case ".nx": return beside("nx.json") ? .nx : nil
        case ".astro": return beside("astro.config.mjs", "astro.config.js", "astro.config.ts", "astro.config.mts", "astro.config.cjs") ? .astro : nil
        case ".docusaurus":
            return beside("docusaurus.config.js", "docusaurus.config.ts", "docusaurus.config.mjs", "docusaurus.config.mts", "docusaurus.config.cjs")
                ? .docusaurus : nil
        case ".expo": return beside("app.json", "app.config.js", "app.config.ts") ? .expo : nil
        case "output":
            // `vercel build` or a framework's Vercel adapter: the project's
            // vercel.json, the .vercel/project.json link, or the Build
            // Output API's own config.json.
            guard parent.lastPathComponent == ".vercel" else { return nil }
            return within(".vercel", project: "vercel.json") || beside("project.json") || inside("config.json") ? .vercelOutput : nil
        case "tmp": return within(".wrangler", project: "wrangler.toml", "wrangler.json", "wrangler.jsonc") ? .wrangler : nil
        case "coverage":
            // "coverage" is a common folder name: it has to hold a report too.
            guard beside("package.json") else { return nil }
            return inside("lcov.info", "lcov-report", "coverage-final.json", "clover.xml") ? .coverage : nil
        case "dist", "out":
            // Libraries sometimes commit dist/: only output Git ignores.
            return beside("package.json") && gitIgnores(dir) ? .jsBuild : nil
        case ".output": return beside("package.json", "nuxt.config.ts", "nuxt.config.js", "nitro.config.ts") ? .nitro : nil
        case "storybook-static": return beside("package.json") && gitIgnores(dir) ? .storybook : nil
        case "vendor": return beside("composer.json") && gitIgnores(dir) ? .composerVendor : nil
        case ".vite": return beside("package.json", "vite.config.ts", "vite.config.js", "vite.config.mjs") ? .vite : nil
        case ".react-router": return beside("package.json") ? .reactRouter : nil
        case ".open-next": return beside("package.json") ? .openNext : nil
        case "target":
            if beside("Cargo.toml") { return .rustTarget }
            return beside("pom.xml") ? .mavenTarget : nil
        case "build":
            if beside("build.gradle", "build.gradle.kts") { return .gradleBuild }
            if beside("pubspec.yaml") { return .flutterBuild }
            if beside("CMakeLists.txt") && (inside("CMakeCache.txt") || gitIgnores(dir)) { return .cmakeBuild }
            return beside("package.json") && gitIgnores(dir) ? .jsBuild : nil
        case "cmake-build-debug", "cmake-build-release", "cmake-build-relwithdebinfo", "cmake-build-minsizerel":
            return beside("CMakeLists.txt") ? .cmakeBuild : nil
        case ".codegraph": return inside("codegraph.db") || beside(".git") ? .codegraph : nil
        case ".gradle": return beside("settings.gradle", "settings.gradle.kts", "build.gradle", "build.gradle.kts") ? .gradleCache : nil
        case ".cxx": return beside("build.gradle", "build.gradle.kts") ? .androidCxx : nil
        case ".venv", "venv": return inside("pyvenv.cfg") ? .pythonVenv : nil
        case "__pycache__": return .pythonCache
        case ".pytest_cache", ".mypy_cache", ".ruff_cache":
            // Each tool tags its cache with a CACHEDIR.TAG, wherever it ran.
            return inside("CACHEDIR.TAG") ? .pythonToolCache : nil
        case ".tox": return beside("tox.ini", "pyproject.toml", "setup.py", "setup.cfg") ? .tox : nil
        case ".hypothesis": return beside("pyproject.toml", "pytest.ini", "setup.py", "setup.cfg", "tox.ini") ? .hypothesis : nil
        case ".build": return beside("Package.swift") ? .swiftBuild : nil
        case "Pods": return beside("Podfile") ? .pods : nil
        case "Build": return within("Carthage", project: "Cartfile", "Cartfile.resolved") ? .carthageBuild : nil
        case ".dart_tool": return beside("pubspec.yaml") ? .dartTool : nil
        case ".zig-cache", "zig-cache": return beside("build.zig") ? .zigCache : nil
        case ".terraform": return besideSuffix(".tf") ? .terraform : nil
        case "bin", "obj": return besideSuffix(".csproj", ".fsproj", ".vbproj") ? .dotnet : nil
        case "_build", "deps": return beside("mix.exs") ? .elixir : nil
        case ".stack-work": return beside("stack.yaml", "package.yaml") || besideSuffix(".cabal") ? .haskell : nil
        case "dist-newstyle": return beside("cabal.project") || besideSuffix(".cabal") ? .haskell : nil
        default: return nil
        }
    }

    /// Files beside a virtualenv that pin what goes in it, so recreating
    /// it gives the same packages.
    static let pythonLockfiles: Set<String> = [
        "uv.lock", "poetry.lock", "Pipfile.lock", "pdm.lock", "pylock.toml", "conda-lock.yml", "requirements.lock",
    ]

    /// Why removing this folder at `dir` could lose something the rebuild
    /// doesn't bring back, or nil when it's pure output. A caveat makes the
    /// folder something to tick rather than cleaned by default.
    func caveat(at dir: URL) -> String? {
        let parent = dir.deletingLastPathComponent()
        switch self {
        case .pythonVenv:
            let beside = (try? FileManager.default.contentsOfDirectory(atPath: parent.path)) ?? []
            let pinned = beside.contains { name in
                Self.pythonLockfiles.contains(name) || (name.hasPrefix("requirements") && name.hasSuffix(".txt"))
            }
            return pinned ? nil
                : "A Python virtualenv with no lockfile or requirements file beside it, so the exact packages in it may be hard to reinstall."
        case .pods:
            return Self.gitIgnores(dir) ? nil
                : "CocoaPods folder that Git doesn't ignore, so it may be checked in with the project. pod install brings it back, but committed or patched pods would show as changes."
        case .composerVendor:
            return "Composer packages. composer install brings them back, but any package edited in place loses its changes."
        case .elixir where dir.lastPathComponent == "deps":
            return "Elixir dependencies. mix deps.get downloads them again, but any dependency edited in place loses its changes."
        default:
            return nil
        }
    }

    /// Whether a .gitignore between `dir` and its repository's root ignores
    /// it: by name anywhere ("dist", "dist/", "**/dist"), by its path from
    /// that .gitignore ("/dist", "apps/web/dist") or the end of it
    /// ("**/web/dist"), within 8 folders of the repository root. Wildcards
    /// aren't expanded. A rule that un-ignores it
    /// ("!dist") wins, whatever its order.
    static func gitIgnores(_ dir: URL) -> Bool {
        let name = dir.lastPathComponent
        var folder = dir.deletingLastPathComponent()
        var relative = name
        var ignored = false
        for _ in 0..<8 {
            // A home-folder .gitignore is usually a global excludes file, and
            // nothing outside a repository is ignored by anything.
            if folder.path == NSHomeDirectory() || folder.path == "/" { return false }
            let text = (try? String(contentsOf: folder.appending(path: ".gitignore"), encoding: .utf8)) ?? ""
            for line in text.split(whereSeparator: \.isNewline) {
                var rule = line.trimmingCharacters(in: .whitespaces)
                guard !rule.isEmpty, !rule.hasPrefix("#") else { continue }
                let negated = rule.hasPrefix("!")
                if negated { rule.removeFirst() }
                let anyDepth = rule.hasPrefix("**/")
                if anyDepth { rule.removeFirst(3) }
                if rule.hasSuffix("/") { rule.removeLast() }
                // A slash anywhere but the end ties the rule to this folder.
                let anchored = rule.contains("/")
                if rule.hasPrefix("/") { rule.removeFirst() }
                let matches = rule == relative || (!anchored && rule == name) || (anyDepth && relative.hasSuffix("/" + rule))
                guard matches else { continue }
                if negated { return false }
                ignored = true
            }
            if FileManager.default.fileExists(atPath: folder.appending(path: ".git").path) { return ignored }
            relative = folder.lastPathComponent + "/" + relative
            folder = folder.deletingLastPathComponent()
        }
        return false
    }
}

/// One build folder on disk, as the index knows it.
struct Artifact: Identifiable, Sendable, Hashable {
    let path: String
    let kind: ArtifactKind
    let bytes: Int64
    /// Newest change anywhere in the project folder that holds it: the
    /// signal for "is this project still being worked on".
    let projectNewest: Int64
    var id: String { path }

    /// The project, for display: "~/projects/app".
    var project: String {
        var folder = path
        for _ in 0..<kind.depth { folder = (folder as NSString).deletingLastPathComponent }
        return folder.replacingOccurrences(of: NSHomeDirectory(), with: "~")
    }
}

/// Finds every confirmed build folder in the index.
enum ArtifactScanner {
    static func scan(_ db: IndexDB) -> [Artifact] {
        guard let named = try? db.rows(named: Array(ArtifactKind.indexNames)) else { return [] }
        // Folders that hold a kind (".wrangler") stand in for the inner
        // folder ("tmp"), looked up inside each one.
        let rows = named.flatMap { row -> [DirRow] in
            guard let inner = ArtifactKind.nestedNames[row.name] else { return [row] }
            return inner.compactMap { try? db.child(of: row.id, named: $0) }
        }

        // Paths share ancestors, so memoize the walk up the tree.
        var paths: [Int64: String] = [:]
        var parents: [Int64: DirRow] = [:]
        func path(_ id: Int64) -> String? {
            if let known = paths[id] { return known }
            guard let row = parents[id] ?? (try? db.row(id)) else { return nil }
            parents[id] = row
            let full = row.parent.map { path($0).map { $0 + "/" + row.name } } ?? row.name
            paths[id] = full
            return full
        }

        var found: [Artifact] = []
        for row in rows where row.total > 0 && row.err == 0 {
            guard let full = path(row.id) else { continue }
            let display = Paths.display(full)
            guard let kind = ArtifactKind.detect(URL(fileURLWithPath: display)) else { continue }
            // The project folder: one up, or two for Carthage/Build.
            var project: DirRow? = row
            for _ in 0..<kind.depth { project = project?.parent.flatMap { parents[$0] ?? (try? db.row($0)) } }
            found.append(Artifact(path: display, kind: kind, bytes: row.total,
                                  projectNewest: project?.newest ?? row.newest))
        }

        // Outermost only: node_modules inside node_modules, or __pycache__
        // inside a venv, is already counted by the outer folder.
        var kept: [Artifact] = []
        var keptPaths = Set<String>()
        for artifact in found.sorted(by: { $0.path < $1.path }) {
            var ancestor = (artifact.path as NSString).deletingLastPathComponent
            var nested = false
            while ancestor.count > 1 {
                if keptPaths.contains(ancestor) { nested = true; break }
                ancestor = (ancestor as NSString).deletingLastPathComponent
            }
            if !nested {
                kept.append(artifact)
                keptPaths.insert(artifact.path)
            }
        }
        return kept.sorted { $0.bytes > $1.bytes }
    }
}

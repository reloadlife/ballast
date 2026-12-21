import Foundation

/// Developer tools: Xcode and simulators, Android, package managers and
/// toolchains, build caches, AI models, containers and virtual machines.
enum KnowledgeDeveloper {
    private static let xcode = ["com.apple.dt.Xcode"]
    private static let simulator = ["com.apple.dt.Xcode", "com.apple.iphonesimulator"]

    private static func deviceSupport(_ platform: String) -> KnowledgeEntry {
        KnowledgeEntry(
            id: "xcode.device-support." + Knowledge.slug(platform), name: "\(platform) device support",
            pathPattern: "Library/Developer/Xcode/\(platform) DeviceSupport", owners: xcode, kind: .cache,
            verdict: .safe, action: .remove,
            regenerates: "Debug files Xcode copied from your devices. It copies them again the next time you connect one."
        )
    }

    private static func cache(_ id: String, _ name: String, _ path: String, owners: [String] = [],
                              action: CleanAction = .remove, _ regenerates: String) -> KnowledgeEntry {
        KnowledgeEntry(id: id, name: name, pathPattern: path, owners: owners, kind: .cache, verdict: .safe,
                       action: action, regenerates: regenerates)
    }

    private static func model(_ id: String, _ name: String, _ path: String, owners: [String] = [],
                              _ regenerates: String) -> KnowledgeEntry {
        KnowledgeEntry(id: id, name: name, pathPattern: path, owners: owners, kind: .model, verdict: .caution,
                       action: .remove, regenerates: regenerates)
    }

    /// A virtual machine or container engine's disk. An app's whole data
    /// folder stays blocked (its own tools clean it); a machine on its own
    /// can go after a tick.
    private static func virtualMachine(_ id: String, _ name: String, _ path: String, owners: [String] = [],
                                       verdict: Safety.Level = .caution, action: CleanAction? = nil,
                                       guidance: String) -> KnowledgeEntry {
        // Pieces of a machine never go on their own: that corrupts its disk.
        KnowledgeEntry(id: id, name: name, pathPattern: path, owners: owners, kind: .userData, verdict: verdict,
                       insideVerdict: .blocked, action: action,
                       regenerates: "Virtual machine disks with everything installed and saved inside them. They can't be brought back.",
                       guidance: guidance)
    }

    private static func toolVersions(_ id: String, _ name: String, _ path: String, _ guidance: String) -> KnowledgeEntry {
        KnowledgeEntry(id: id, name: name, pathPattern: path, kind: .download, verdict: .caution, action: .remove,
                       regenerates: "A tool version you installed. Projects and environments built on it stop working until you install it again.",
                       guidance: guidance)
    }

    static let entries: [KnowledgeEntry] = xcodeEntries + androidEntries + packageEntries + buildEntries
        + modelEntries + agentEntries + containerEntries

    // MARK: Xcode and simulators

    private static let xcodeEntries: [KnowledgeEntry] = [
        KnowledgeEntry(
            id: "xcode.derived-data", name: "Xcode DerivedData", pathPattern: "Library/Developer/Xcode/DerivedData",
            owners: xcode, kind: .buildOutput, verdict: .safe, action: .contents,
            regenerates: "Build products and indexes for every project. Xcode rebuilds a project's on its next build."
        ),
        KnowledgeEntry(
            id: "xcode.archives", name: "Xcode archives", pathPattern: "Library/Developer/Xcode/Archives",
            owners: xcode, kind: .buildOutput, verdict: .caution, action: .remove,
            regenerates: "Apps you archived in Xcode, with the debug symbols that make their crash reports readable. Keep the ones for versions people still use.",
            guidance: "Xcode › Window › Organizer › Archives shows what each one is."
        ),
        deviceSupport("iOS"), deviceSupport("watchOS"), deviceSupport("tvOS"), deviceSupport("macOS"),
        deviceSupport("visionOS"),
        KnowledgeEntry(
            id: "xcode.previews", name: "SwiftUI previews", pathPattern: "Library/Developer/Xcode/UserData/Previews",
            owners: xcode, kind: .buildOutput, verdict: .safe, action: .remove,
            regenerates: "SwiftUI preview builds, rebuilt the next time a preview runs."
        ),
        KnowledgeEntry(
            id: "xcode.device-logs", name: "iOS device logs", pathPattern: "Library/Developer/Xcode/iOS Device Logs",
            owners: xcode, kind: .log, verdict: .safe, action: .remove,
            regenerates: "Crash logs Xcode collected from your devices. It collects new ones when you connect a device."
        ),
        KnowledgeEntry(
            id: "xcode.documentation-cache", name: "Xcode documentation cache",
            pathPattern: "Library/Developer/Xcode/DocumentationCache", owners: xcode, kind: .cache, verdict: .safe, action: .remove,
            regenerates: "Developer documentation Xcode downloaded. It downloads it again when you open the docs."
        ),
        KnowledgeEntry(
            id: "xcode.playground-devices", name: "Playground simulators", pathPattern: "Library/Developer/XCPGDevices",
            owners: xcode, kind: .cache, verdict: .safe, action: .remove,
            regenerates: "Simulators Xcode made to run playgrounds. It makes them again when a playground runs."
        ),
        KnowledgeEntry(
            id: "simulator.caches", name: "Simulator caches", pathPattern: "Library/Developer/CoreSimulator/Caches",
            owners: simulator, kind: .cache, verdict: .safe, action: .remove,
            regenerates: "Shared caches simulators build at first boot. Rebuilt the next time a simulator starts."
        ),
        KnowledgeEntry(
            id: "simulator.device", name: "A simulator device", pathPattern: "Library/Developer/CoreSimulator/Devices/*",
            owners: simulator, kind: .userData, verdict: .blocked,
            action: .command("xcrun simctl delete unavailable"),
            regenerates: "One simulated device with the apps and data installed on it.",
            guidance: "Delete or erase devices in Xcode › Window › Devices and Simulators so Xcode's list stays right."
        ),
        KnowledgeEntry(
            id: "simulator.runtimes", name: "Simulator runtimes", pathPattern: "/Library/Developer/CoreSimulator/Volumes",
            owners: simulator, kind: .download, verdict: .blocked, action: .command("xcrun simctl runtime delete --unusable"),
            regenerates: "iOS, watchOS, tvOS and visionOS runtimes for simulators, mounted from disk images.",
            guidance: "Remove runtimes in Xcode › Settings › Components."
        ),
        KnowledgeEntry(
            id: "simulator.mobileasset-runtimes", name: "iOS Simulator runtime images",
            pathPattern: "/System/Library/AssetsV2/com_apple_MobileAsset_iOSSimulatorRuntime",
            owners: simulator, kind: .download, verdict: .blocked, action: .command("xcrun simctl runtime delete --unusable"),
            regenerates: "Downloaded iOS simulator runtime disk images stored by macOS MobileAsset (often 8+ GB each).",
            guidance: "Remove unused runtimes in Xcode › Settings › Components, or run `xcrun simctl runtime list` and `xcrun simctl runtime delete <id>`."
        ),
        KnowledgeEntry(
            id: "xcode.metal-toolchain", name: "Xcode Metal toolchain images",
            pathPattern: "/System/Library/AssetsV2/com_apple_MobileAsset_MetalToolchain",
            owners: xcode, kind: .download, verdict: .blocked,
            regenerates: "Downloaded Metal compiler toolchains stored by macOS MobileAsset. Older versions can accumulate across Xcode updates.",
            guidance: "Remove unused toolchains in Xcode › Settings › Components."
        ),
    ]

    // MARK: Android

    private static let androidEntries: [KnowledgeEntry] = [
        KnowledgeEntry(
            id: "android.system-images", name: "Android system images", pathPattern: "Library/Android/sdk/system-images",
            kind: .download, verdict: .caution, action: .remove,
            regenerates: "Android emulator system images. The SDK Manager downloads them again, but emulators that use one won't start until it does."
        ),
        KnowledgeEntry(
            id: "android.avd", name: "Android emulators", pathPattern: ".android/avd",
            kind: .userData, verdict: .caution, action: .remove,
            regenerates: "Your Android emulators and everything installed or saved in them. You can make new ones, but these can't be brought back.",
            guidance: "Android Studio › Device Manager deletes them one by one."
        ),
        cache("android.cache", "Android SDK cache", ".android/cache", "Downloads the Android tools fetch again."),
        KnowledgeEntry(
            id: "android.ndk", name: "Android NDK version", pathPattern: "Library/Android/sdk/ndk/*",
            kind: .download, verdict: .caution, action: .remove,
            regenerates: "An Android NDK toolchain version. Older versions beside a newer one are usually unused unless an older project pins them.",
            guidance: "Manage NDK versions in Android Studio › SDK Manager › SDK Tools.",
            olderVersionsSafe: true
        ),
        KnowledgeEntry(
            id: "android.build-tools", name: "Android SDK build-tools version",
            pathPattern: "Library/Android/sdk/build-tools/*", kind: .download, verdict: .caution, action: .remove,
            regenerates: "An Android SDK build-tools version. Older versions beside a newer one can be reinstalled via SDK Manager if needed.",
            guidance: "Manage build-tools in Android Studio › SDK Manager › SDK Tools.",
            olderVersionsSafe: true
        ),
    ]

    // MARK: Package managers and toolchains

    private static let packageEntries: [KnowledgeEntry] = [
        cache("npm.cache", "npm cache", ".npm", action: .command("npm cache clean --force"),
              "Packages npm downloaded. The next install downloads what it needs."),
        cache("bun.cache", "Bun install cache", ".bun/install/cache", action: .command("bun pm cache rm"),
              "Packages Bun downloaded. The next install downloads what it needs."),
        cache("pnpm.store", "pnpm store", "Library/pnpm/store", action: .command("pnpm store prune"),
              "Packages pnpm keeps for every project. The next install downloads what it needs."),
        cache("yarn.cache", "Yarn cache", "Library/Caches/Yarn", "Packages Yarn downloaded."),
        cache("yarn.berry-cache", "Yarn cache (Berry)", ".yarn/berry/cache", "Packages Yarn downloaded."),
        cache("pip.cache", "pip cache", "Library/Caches/pip", action: .command("pip3 cache purge"),
              "Packages pip downloaded. The next install downloads what it needs."),
        cache("uv.cache", "uv cache", ".cache/uv", action: .command("uv cache prune"),
              "Packages and Python builds uv downloaded. The next sync downloads what it needs."),
        cache("uv.cache-library", "uv cache", "Library/Caches/uv", action: .command("uv cache prune"),
              "Packages and Python builds uv downloaded. The next sync downloads what it needs."),
        cache("cocoapods.cache", "CocoaPods cache", "Library/Caches/CocoaPods", action: .command("pod cache clean --all"),
              "Pods CocoaPods downloaded. The next pod install downloads what it needs."),
        cache("cocoapods.repos", "CocoaPods spec repos", ".cocoapods/repos",
              "The index of every pod. pod install or pod repo update downloads it again."),
        cache("swiftpm.cache", "Swift package cache", "Library/Caches/org.swift.swiftpm",
              "Package checkouts SwiftPM keeps for every project. Resolved again on the next build."),
        cache("carthage.cache", "Carthage cache", "Library/Caches/org.carthage.CarthageKit",
              "Dependencies Carthage downloaded."),
        cache("deno.cache", "Deno cache", "Library/Caches/deno", action: .command("deno clean"),
              "Modules Deno downloaded and compiled."),
        cache("composer.cache", "Composer cache", "Library/Caches/composer", action: .command("composer clear-cache"),
              "Packages Composer downloaded."),
        cache("composer.cache-home", "Composer cache", ".composer/cache", action: .command("composer clear-cache"),
              "Packages Composer downloaded."),
        cache("go.modules", "Go module cache", "go/pkg/mod", action: .command("go clean -modcache"),
              "Modules Go downloaded. The next build downloads what it needs."),
        cache("go.build-cache", "Go build cache", "Library/Caches/go-build", action: .command("go clean -cache"),
              "Compiled packages Go reuses between builds."),
        cache("golangci-lint.cache", "golangci-lint cache", "Library/Caches/golangci-lint",
              action: .command("golangci-lint cache clean"), "Lint results golangci-lint reuses between runs."),
        cache("gradle.caches", "Gradle caches", ".gradle/caches",
              "Dependencies and build caches. The next Gradle build downloads and rebuilds what it needs."),
        cache("gradle.wrapper", "Gradle wrapper downloads", ".gradle/wrapper/dists",
              "Gradle versions downloaded by project wrappers. The next build downloads the one it needs."),
        cache("gradle.daemon", "Gradle daemon logs", ".gradle/daemon", "Logs and state of Gradle's background daemons."),
        KnowledgeEntry(
            id: "maven.repository", name: "Maven repository", pathPattern: ".m2/repository", kind: .download,
            verdict: .caution, action: .remove,
            regenerates: "Every library Maven has downloaded. Builds download them again, which can take a long time, and anything you installed locally with mvn install is gone."
        ),
        cache("cargo.registry", "Cargo registry", ".cargo/registry", action: .contents,
              "Crates Cargo downloaded. The next build downloads what it needs."),
        cache("cargo.git", "Cargo git checkouts", ".cargo/git", "Git dependencies Cargo checked out."),
        KnowledgeEntry(
            id: "cargo.bin", name: "Tools installed with cargo install", pathPattern: ".cargo/bin", kind: .download,
            verdict: .caution,
            regenerates: "Commands you installed, and the rustup shims. Your shell stops finding them until you install them again."
        ),
        toolVersions("rustup.toolchains", "A Rust toolchain", ".rustup/toolchains/*", "rustup toolchain uninstall <name> removes one cleanly."),
        toolVersions("pyenv.versions", "A Python version (pyenv)", ".pyenv/versions/*", "pyenv uninstall <version> removes one cleanly."),
        toolVersions("nvm.versions", "A Node.js version (nvm)", ".nvm/versions/node/*", "nvm uninstall <version> removes one cleanly."),
        cache("nvm.cache", "nvm download cache", ".nvm/.cache", "Node.js downloads nvm keeps. It downloads them again when needed."),
        toolVersions("fnm.versions", "A Node.js version (fnm)", ".local/share/fnm/node-versions/*", "fnm uninstall <version> removes one cleanly."),
        toolVersions("uv.python", "A Python version (uv)", ".local/share/uv/python/*", "uv python uninstall <version> removes one cleanly."),
        toolVersions("mise.installs", "A tool version (mise)", ".local/share/mise/installs/*/*", "mise uninstall <tool>@<version> removes one cleanly."),
        cache("mise.downloads", "mise download cache", ".local/share/mise/downloads", "Archives mise downloaded when installing tools."),
        cache("mise.cache", "mise cache", "Library/Caches/mise", "Cached tool metadata and downloads mise recreates when needed."),
        toolVersions("asdf.installs", "A tool version (asdf)", ".asdf/installs/*/*", "asdf uninstall <plugin> <version> removes one cleanly."),
        toolVersions("pipx.venvs", "A pipx tool environment", ".local/pipx/venvs/*", "pipx uninstall <package> removes one cleanly."),
        toolVersions("conda.envs", "A conda environment", "*conda*/envs/*", "conda env remove --name <name> removes one cleanly."),
        toolVersions("conda.envs-forge", "A conda environment", "*forge3/envs/*", "conda env remove --name <name> removes one cleanly."),
        KnowledgeEntry(
            id: "conda.pkgs", name: "conda package cache", pathPattern: "*conda*/pkgs", kind: .cache,
            verdict: .caution, action: .command("conda clean --all --yes"),
            regenerates: "Packages conda downloaded. Environments may link to files in here, so let conda decide what's unused.",
            guidance: "conda clean --all removes what no environment needs."
        ),
        KnowledgeEntry(
            id: "conda.pkgs-forge", name: "conda package cache", pathPattern: "*forge3/pkgs", kind: .cache,
            verdict: .caution, action: .command("conda clean --all --yes"),
            regenerates: "Packages conda downloaded. Environments may link to files in here, so let conda decide what's unused.",
            guidance: "conda clean --all removes what no environment needs."
        ),
        KnowledgeEntry(
            id: "conda.pkgs-home", name: "conda package cache", pathPattern: ".conda/pkgs", kind: .cache,
            verdict: .caution, action: .command("conda clean --all --yes"),
            regenerates: "Packages conda downloaded. Environments may link to files in here, so let conda decide what's unused.",
            guidance: "conda clean --all removes what no environment needs."
        ),
        cache("pub.hosted", "Dart and Flutter packages", ".pub-cache/hosted",
              "Packages pub downloaded. flutter pub get or dart pub get downloads them again."),
        cache("pub.git", "Dart and Flutter git packages", ".pub-cache/git", "Git packages pub checked out."),
        KnowledgeEntry(
            id: "pub.cache", name: "Dart and Flutter pub cache", pathPattern: ".pub-cache", kind: .cache,
            verdict: .caution,
            regenerates: "Downloaded packages, plus tools you installed with pub global activate, which don't come back on their own."
        ),
        cache("homebrew.cache", "Homebrew downloads", "Library/Caches/Homebrew", action: .command("brew cleanup -s --prune=all"),
              "Bottles and source Homebrew downloaded. It downloads them again for the next install or upgrade."),
        KnowledgeEntry(
            id: "homebrew.intel", name: "Homebrew (Intel)", pathPattern: "/usr/local/Homebrew", kind: .system,
            verdict: .blocked, action: .command("brew cleanup -s --prune=all"),
            regenerates: "Homebrew itself on an Intel Mac or under Rosetta.",
            guidance: "Remove packages with brew uninstall."
        ),
    ]

    // MARK: Build tools and test browsers

    private static let buildEntries: [KnowledgeEntry] = [
        cache("playwright.browsers", "Playwright browsers", "Library/Caches/ms-playwright",
              "Browsers Playwright downloaded for tests. npx playwright install fetches them again."),
        cache("puppeteer.browsers", "Puppeteer browsers", ".cache/puppeteer",
              "Browsers Puppeteer downloaded. The next install downloads them again."),
        cache("electron.downloads", "Electron downloads", "Library/Caches/electron",
              "Electron builds npm packages downloaded. The next install downloads them again."),
        cache("electron-builder.cache", "electron-builder cache", "Library/Caches/electron-builder",
              "Tools electron-builder downloaded to package apps."),
        cache("node-gyp.headers", "node-gyp headers", "Library/Caches/node-gyp",
              "Node.js headers for compiling native modules. Downloaded again on the next native build."),
        cache("node-gyp.headers-home", "node-gyp headers", ".node-gyp",
              "Node.js headers for compiling native modules. Downloaded again on the next native build."),
        KnowledgeEntry(
            id: "bazel.output", name: "Bazel output", pathPattern: "/private/var/tmp/_bazel_*", kind: .buildOutput,
            verdict: .safe, action: .command("bazel clean --expunge"),
            regenerates: "Bazel's build outputs and downloaded dependencies. The next build makes them again.",
            guidance: "bazel clean --expunge in each workspace removes them the way Bazel expects."
        ),
        cache("bazelisk.cache", "Bazelisk downloads", "Library/Caches/bazelisk", "Bazel versions Bazelisk downloaded."),
        cache("ccache.cache", "ccache", "Library/Caches/ccache", action: .command("ccache --clear"),
              "Compiler results ccache reuses. Builds are slower until it fills again."),
        cache("ccache.cache-home", "ccache", ".ccache", action: .command("ccache --clear"),
              "Compiler results ccache reuses. Builds are slower until it fills again."),
        cache("sccache.cache", "sccache", "Library/Caches/Mozilla.sccache",
              "Compiler results sccache reuses. Builds are slower until it fills again."),
        cache("unity.cache", "Unity cache", "Library/Unity/cache",
              "Packages and assets Unity downloaded. Downloaded again when a project needs them."),
        cache("pre-commit.cache", "pre-commit environments", ".cache/pre-commit",
              "Hook environments pre-commit installs again on the next commit."),
    ]

    // MARK: AI models

    private static let modelEntries: [KnowledgeEntry] = [
        model("models.huggingface", "Hugging Face models", ".cache/huggingface",
              "Models and datasets downloaded from Hugging Face. They download again when needed, which can take a long time."),
        model("models.lm-studio-cache", "LM Studio models", ".cache/lm-studio", owners: ["ai.elementlabs.lmstudio"],
              "Models you downloaded in LM Studio. You'd have to download them again to use them."),
        model("models.lm-studio", "LM Studio models", ".lmstudio/models", owners: ["ai.elementlabs.lmstudio"],
              "Models you downloaded in LM Studio. You'd have to download them again to use them."),
        model("models.torch", "PyTorch Hub models", ".cache/torch",
              "Models and weights PyTorch downloaded. Scripts download them again, which can take a long time."),
        model("models.whisper", "Whisper models", ".cache/whisper",
              "Speech-recognition models Whisper downloaded. They download again when used."),
        model("models.ollama", "Ollama models", ".ollama/models", owners: ["com.electron.ollama", "Ollama"],
              "Models you pulled with Ollama. You'd have to pull them again to use them."),
        model("models.mlx", "MLX models", ".cache/mlx",
              "Apple Silicon MLX model weights downloaded locally. They download again when needed."),
    ]

    // MARK: AI coding agents (Claude, T3 Code, Codex, Cursor, Gemini, Grok, OpenCode)

    private static let claudeOwners = ["com.anthropic.claudefordesktop"]
    private static let t3Owners = ["com.t3code.app", "t3code", "T3 Code"]
    private static let cursorOwners = ["com.todesktop.230313mzl4w4u92"]
    private static let codexOwners = ["com.openai.codex", "Codex"]

    private static let agentEntries: [KnowledgeEntry] =
        Knowledge.electron("claude.desktop", "Claude", root: "Library/Application Support/Claude", owners: claudeOwners,
                           extra: [("logs", "logs")])
        + Knowledge.electron("t3code.v2", "T3 Code", root: "Library/Application Support/t3code-v2", owners: t3Owners)
        + Knowledge.electron("t3code.alpha", "T3 Code", root: "Library/Application Support/T3 Code (Alpha)", owners: t3Owners)
        + [
            // Claude Code & Claude Desktop
            KnowledgeEntry(
                id: "claude.scratch-workspaces", name: "Claude scratch workspaces",
                pathPattern: "Library/Application Support/Claude/scratch-workspaces", owners: claudeOwners,
                kind: .cache, verdict: .caution, action: .remove,
                regenerates: "Temporary workspaces Claude Desktop created for tasks. Active sessions may still reference them."
            ),
            KnowledgeEntry(
                id: "claude.code-sessions", name: "Claude Desktop Code sessions",
                pathPattern: "Library/Application Support/Claude/claude-code-sessions", owners: claudeOwners,
                kind: .cache, verdict: .caution, action: .remove,
                regenerates: "Session state Claude Desktop kept for Claude Code runs. Removing it clears past session previews."
            ),
            KnowledgeEntry(
                id: "claude.code-fixed", name: "Claude Code runtime copies",
                pathPattern: "Library/Application Support/Claude/claude-code-fixed", owners: claudeOwners,
                kind: .download, verdict: .caution, action: .remove,
                regenerates: "Pinned Claude Code runtime binaries Claude Desktop downloaded. Claude downloads them again if needed."
            ),
            KnowledgeEntry(
                id: "claude.cli-versions", name: "Claude Code CLI version",
                pathPattern: ".local/share/claude/versions/*", kind: .download, verdict: .blocked,
                regenerates: "A downloaded Claude Code binary. Older versions beside the newest one are left over after upgrades.",
                olderVersionsSafe: true
            ),
            KnowledgeEntry(
                id: "claude.project-history", name: "Claude Code project transcripts",
                pathPattern: ".claude/projects/*", kind: .log, verdict: .caution, action: .remove,
                regenerates: "Saved conversation transcripts and tool logs for one project. Removing it clears Claude Code's session history for that project."
            ),

            // T3 Code
            cache("t3code.updater", "T3 Code updater cache", "Library/Caches/t3code-updater", owners: t3Owners,
                  "Downloaded T3 Code installers left behind by the auto-updater."),
            cache("t3code.caches", "T3 Code caches", ".t3/caches", owners: t3Owners, action: .contents,
                  "Cached tool data and worktree checkouts T3 Code rebuilds when needed."),
            KnowledgeEntry(
                id: "t3code.logs", name: "T3 Code logs", pathPattern: ".t3/userdata/logs", owners: t3Owners,
                kind: .log, verdict: .quitFirst, action: .contents,
                regenerates: "Server and provider logs T3 Code writes as it runs."
            ),
            KnowledgeEntry(
                id: "t3code.recovery", name: "T3 Code recovery snapshot", pathPattern: ".t3/recovery/*", owners: t3Owners,
                kind: .backup, verdict: .caution, action: .remove,
                regenerates: "A recovery backup T3 Code saved during an upgrade or maintenance run. It isn't recreated once removed."
            ),
            KnowledgeEntry(
                id: "t3code.legacy-db", name: "T3 Code legacy v1 database", pathPattern: ".t3/userdata/state.sqlite",
                owners: t3Owners, kind: .backup, verdict: .caution, action: .remove,
                regenerates: "Old T3 Code v1 state database superseded by statev2.sqlite. Removing it frees space without affecting v2 threads."
            ),
            KnowledgeEntry(
                id: "t3code.antigravity-logs", name: "T3 Code agent run logs",
                pathPattern: ".t3/userdata/providers/antigravity/*/antigravity-acp/brain/*/.system_generated",
                owners: t3Owners, kind: .log, verdict: .caution, action: .remove,
                regenerates: "Generated tool output and task logs from an agent conversation. Removing them frees space while keeping the workspace intact."
            ),

            // Codex
            KnowledgeEntry(
                id: "codex.archived-sessions", name: "Codex archived sessions", pathPattern: ".codex/archived_sessions",
                owners: codexOwners, kind: .log, verdict: .caution, action: .remove,
                regenerates: "Archived Codex session rollouts and transcripts. Removing them clears old history permanently."
            ),
            KnowledgeEntry(
                id: "codex.sessions", name: "Codex session transcripts", pathPattern: ".codex/sessions",
                owners: codexOwners, kind: .log, verdict: .caution, action: .remove,
                regenerates: "Saved Codex session rollouts. Removing them clears session history."
            ),
            KnowledgeEntry(
                id: "codex.packages", name: "Codex downloaded packages", pathPattern: ".codex/packages",
                owners: codexOwners, kind: .download, verdict: .caution, action: .remove,
                regenerates: "Standalone and daemon packages Codex downloaded. Codex downloads what it needs again."
            ),

            // Cursor
            KnowledgeEntry(
                id: "cursor.sandbox-cache", name: "Cursor sandbox cache",
                pathPattern: TemporarySuggestions.cursorSandboxKnowledgePattern,
                owners: cursorOwners, kind: .cache, verdict: .quitFirst, action: .remove,
                regenerates: "Redirected build caches Cursor's sandbox writes (Go, npm, Cargo, pip and similar tools). The next sandboxed command rebuilds them."
            ),
            cache("cursor.plugin-cache", "Cursor plugin cache", ".cursor/plugins/cache", owners: cursorOwners,
                  "Cached plugin assets Cursor downloads again as needed."),
            KnowledgeEntry(
                id: "cursor.projects", name: "Cursor project agent history", pathPattern: ".cursor/projects/*",
                owners: cursorOwners, kind: .log, verdict: .caution, action: .remove,
                regenerates: "Saved Cursor agent transcripts and indexing data for one project."
            ),
            KnowledgeEntry(
                id: "cursor.agent-versions", name: "Cursor Agent CLI version",
                pathPattern: ".local/share/cursor-agent/versions/*", owners: cursorOwners, kind: .download,
                verdict: .blocked,
                regenerates: "A downloaded Cursor Agent binary. Older versions beside the newest one are left over after upgrades.",
                olderVersionsSafe: true
            ),

            // Gemini / Antigravity CLI
            KnowledgeEntry(
                id: "gemini.brain-logs", name: "Antigravity CLI agent logs",
                pathPattern: ".gemini/antigravity-cli/brain/*/.system_generated", kind: .log, verdict: .caution,
                action: .remove,
                regenerates: "Generated step outputs and task logs from an Antigravity CLI conversation."
            ),
            KnowledgeEntry(
                id: "local.bin-old", name: "Old CLI upgrade backup", pathPattern: ".local/bin/*.old",
                kind: .download, verdict: .safe, action: .remove,
                regenerates: "Previous binary kept during a self-update. The current binary beside it stays untouched."
            ),

            // Grok
            cache("grok.downloads", "Grok CLI downloads", ".grok/downloads",
                  "Old Grok CLI release binaries left behind after updates."),
            cache("grok.marketplace-cache", "Grok marketplace cache", ".grok/marketplace-cache",
                  "Cached plugin metadata Grok downloads again when needed."),
            KnowledgeEntry(
                id: "grok.daemon-sessions", name: "Grok daemon sessions", pathPattern: ".grok/agent-host-daemon/sessions",
                kind: .log, verdict: .caution, action: .remove,
                regenerates: "Saved session transcripts from Grok's background agent daemon."
            ),
            KnowledgeEntry(
                id: "grok.sessions", name: "Grok sessions", pathPattern: ".grok/sessions",
                kind: .log, verdict: .caution, action: .remove,
                regenerates: "Saved Grok CLI session transcripts."
            ),

            // Cloud Code
            cache("cloud-code.lsp-logs", "Cloud Code LSP logs", "Library/Application Support/cloud-code/duet-ai-lsp/logs",
                  "Diagnostic logs written by Cloud Code's language server."),
            KnowledgeEntry(
                id: "cloud-code.versions", name: "Cloud Code CLI version",
                pathPattern: "Library/Application Support/cloud-code/bin/versions/*", kind: .download,
                verdict: .blocked,
                regenerates: "A downloaded Cloud Code binary. Older versions beside the newest one are left over after upgrades.",
                olderVersionsSafe: true
            ),

            // AgentHarness VM cache & rollback images
            cache("agentharness.cache", "AgentHarness cache", "Library/Application Support/AgentHarness/cache",
                  "Cached packs and assets AgentHarness downloads again when needed."),
            KnowledgeEntry(
                id: "agentharness.vm-before-update", name: "AgentHarness pre-update VM backup",
                pathPattern: "Library/Application Support/AgentHarness/vm/*-before-update*",
                kind: .backup, verdict: .caution, action: .remove,
                regenerates: "A rollback copy of the AgentHarness VM disk saved before an update. The active disk.raw stays untouched."
            ),
            KnowledgeEntry(
                id: "agentharness.vm-plugin-install", name: "AgentHarness staging VM image",
                pathPattern: "Library/Application Support/AgentHarness/vm/*.plugin-install",
                kind: .backup, verdict: .caution, action: .remove,
                regenerates: "A staging copy of the AgentHarness base VM image left over from plugin installation. The active disk.raw and base.raw stay untouched."
            ),
            virtualMachine("agentharness.vm", "AgentHarness virtual machine", "Library/Application Support/AgentHarness/vm",
                           verdict: .blocked,
                           guidance: "Clean pre-update or staging disk copies instead of removing the active disk.raw."),
        ]

    // MARK: Containers and virtual machines

    private static let containerEntries: [KnowledgeEntry] = [
        KnowledgeEntry(
            id: "claude.vm-bundles", name: "Claude's Linux VM image", pathPattern: "Library/Application Support/Claude/vm_bundles",
            owners: ["com.anthropic.claudefordesktop"], kind: .download, verdict: .caution, insideVerdict: .blocked, action: .remove,
            regenerates: "The Linux virtual machine Claude downloads to run tasks. Claude downloads it again the next time a task needs it."
        ),
        virtualMachine("docker.desktop", "Docker Desktop's disk", "Library/Containers/com.docker.docker",
                       owners: ["com.docker.docker"], verdict: .blocked, action: .command(Catalog.dockerPrune),
                       guidance: "Free space with docker system prune, or Docker Desktop › Troubleshoot › Clean / Purge data. The disk file shrinks only after Docker compacts it."),
        virtualMachine("orbstack.disk", "OrbStack's disk", "Library/Group Containers/HUAQ24HBR6.dev.orbstack",
                       owners: ["dev.kdrag0n.MacVirt"], verdict: .blocked, action: .command(Catalog.dockerPrune),
                       guidance: "Free space with docker system prune, or delete machines in OrbStack."),
        virtualMachine("colima.disk", "Colima's virtual machines", ".colima", action: .command(Catalog.dockerPrune),
                       guidance: "colima delete removes a machine cleanly."),
        virtualMachine("lima.disk", "Lima virtual machines", ".lima", guidance: "limactl delete <name> removes one cleanly."),
        virtualMachine("podman.machines", "Podman machines", ".local/share/containers/podman/machine",
                       guidance: "podman machine rm removes one cleanly."),
        virtualMachine("rancher.disk", "Rancher Desktop's virtual machine", "Library/Application Support/rancher-desktop/lima",
                       owners: ["io.rancherdesktop.app"], verdict: .blocked, guidance: "Use Troubleshooting › Factory Reset in Rancher Desktop."),
        virtualMachine("utm.machines", "A UTM virtual machine", "Library/Containers/com.utmapp.UTM/Data/Documents/*.utm",
                       owners: ["com.utmapp.UTM"], guidance: "Delete machines in UTM."),
        virtualMachine("parallels.machines", "A Parallels virtual machine", "Parallels/*.pvm",
                       owners: ["com.parallels.desktop.console"], guidance: "Remove machines in Parallels Desktop's Control Center."),
    ]
}

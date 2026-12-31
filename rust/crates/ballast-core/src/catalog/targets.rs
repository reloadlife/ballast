//! Known space hogs by system, looked up in the index on every reload.

use super::Category::{AppData, Caches, Developer, Personal};
use super::{Category, CleanAction, Target};
use crate::system::System;
use How::*;

/// Never with --volumes: volumes hold databases and other data.
pub const DOCKER_PRUNE: &str = "docker system prune --force";
/// Clears build caches only; images and volumes stay.
pub const DOCKER_BUILDER_PRUNE: &str = "docker builder prune --all --force";
/// Removes images not used by any container; volumes stay.
pub const DOCKER_IMAGE_PRUNE: &str = "docker image prune --all --force";

#[allow(clippy::upper_case_acronyms)]
enum How {
    /// Review by hand.
    None,
    REMOVE,
    EMPTY,
    TRASH,
    Run(&'static str),
}

/// Name, path ("~" is home), category, how it's cleaned, and what to run in
/// a terminal when Ballast itself won't.
type Row = (&'static str, &'static str, Category, How, Option<&'static str>);

pub(super) fn all(system: System, home: &str) -> Vec<Target> {
    let rows = match system {
        System::Mac => mac(),
        System::Linux => linux(),
        System::Windows => windows(),
    };
    rows.into_iter()
        .map(|(name, path, category, how, terminal)| {
            let path = path.strip_prefix('~').map_or(path.to_owned(), |rest| format!("{home}{rest}"));
            let action = match how {
                None => Option::None,
                REMOVE => Some(CleanAction::Remove),
                EMPTY => Some(CleanAction::Contents),
                TRASH => Some(CleanAction::EmptyTrash),
                Run(command) => Some(CleanAction::Command(command.into())),
            };
            Target { terminal_command: terminal.map(str::to_owned), ..Target::new(name, path, category, action) }
        })
        .collect()
}

#[rustfmt::skip]
fn mac() -> Vec<Row> { vec![
    ("User caches", "~/Library/Caches", Caches, EMPTY, Option::None),
    ("Chrome cache (safe)", "~/Library/Caches/Google/Chrome", Caches, REMOVE, Option::None),
    ("Chrome updater cache", "~/Library/Application Support/Google/GoogleUpdater/crx_cache", Caches, REMOVE, Option::None),
    ("Go build cache", "~/Library/Caches/go-build", Caches, Run("go clean -cache"), Option::None),
    ("T3 Code updater cache", "~/Library/Caches/t3code-updater", Caches, REMOVE, Option::None),
    ("npm cache", "~/.npm", Caches, Run("npm cache clean --force"), Option::None),
    ("Bun install cache", "~/.bun/install/cache", Caches, Run("bun pm cache rm"), Option::None),
    ("pnpm store", "~/Library/pnpm/store", Caches, Run("pnpm store prune"), Option::None),
    ("Yarn cache", "~/Library/Caches/Yarn", Caches, REMOVE, Option::None),
    ("Yarn cache (Berry)", "~/.yarn/berry/cache", Caches, REMOVE, Option::None),
    ("pip cache", "~/Library/Caches/pip", Caches, Run("pip3 cache purge"), Option::None),
    ("Composer cache", "~/Library/Caches/composer", Caches, Run("composer clear-cache"), Option::None),
    ("Composer cache", "~/.composer/cache", Caches, Run("composer clear-cache"), Option::None),
    ("CocoaPods cache", "~/Library/Caches/CocoaPods", Caches, Run("pod cache clean --all"), Option::None),
    ("Swift package cache", "~/Library/Caches/org.swift.swiftpm", Caches, REMOVE, Option::None),
    ("Carthage cache", "~/Library/Caches/org.carthage.CarthageKit", Caches, REMOVE, Option::None),
    ("Deno cache", "~/Library/Caches/deno", Caches, Run("deno clean"), Option::None),
    ("~/.cache (uv, puppeteer, …)", "~/.cache", Caches, EMPTY, Option::None),
    ("Hugging Face models", "~/.cache/huggingface", Caches, REMOVE, Option::None),
    ("Go module & build cache", "~/go/pkg", Caches, Run("go clean -modcache -cache"), Option::None),
    ("Gradle caches", "~/.gradle/caches", Caches, REMOVE, Option::None),
    ("Gradle wrapper downloads", "~/.gradle/wrapper/dists", Caches, REMOVE, Option::None),
    ("Maven repository", "~/.m2/repository", Caches, REMOVE, Option::None),
    ("Cargo registry", "~/.cargo/registry", Caches, EMPTY, Option::None),
    ("Logs", "~/Library/Logs", Caches, EMPTY, Option::None),
    ("Trash", "~/.Trash", Caches, TRASH, Option::None),
    ("iPhone software downloads", "~/Library/iTunes/iPhone Software Updates", Caches, REMOVE, Option::None),
    ("iPad software downloads", "~/Library/iTunes/iPad Software Updates", Caches, REMOVE, Option::None),
    ("Mail attachments you opened", "~/Library/Containers/com.apple.mail/Data/Library/Mail Downloads", Caches, REMOVE, Option::None),
    ("Previous iTunes libraries", "~/Music/iTunes/Previous iTunes Libraries", Caches, REMOVE, Option::None),
    ("Homebrew", "/opt/homebrew", Developer, Run("brew cleanup -s --prune=all"), Option::None),
    ("Xcode DerivedData", "~/Library/Developer/Xcode/DerivedData", Developer, EMPTY, Option::None),
    ("Xcode archives", "~/Library/Developer/Xcode/Archives", Developer, REMOVE, Option::None),
    ("iOS device support", "~/Library/Developer/Xcode/iOS DeviceSupport", Developer, REMOVE, Option::None),
    ("watchOS device support", "~/Library/Developer/Xcode/watchOS DeviceSupport", Developer, REMOVE, Option::None),
    ("tvOS device support", "~/Library/Developer/Xcode/tvOS DeviceSupport", Developer, REMOVE, Option::None),
    ("macOS device support", "~/Library/Developer/Xcode/macOS DeviceSupport", Developer, REMOVE, Option::None),
    ("visionOS device support", "~/Library/Developer/Xcode/visionOS DeviceSupport", Developer, REMOVE, Option::None),
    ("iOS device logs", "~/Library/Developer/Xcode/iOS Device Logs", Developer, REMOVE, Option::None),
    ("Xcode documentation cache", "~/Library/Developer/Xcode/DocumentationCache", Developer, REMOVE, Option::None),
    ("SwiftUI previews", "~/Library/Developer/Xcode/UserData/Previews", Developer, REMOVE, Option::None),
    ("Simulator devices", "~/Library/Developer/CoreSimulator", Developer, Run("xcrun simctl delete unavailable"), Option::None),
    ("Simulator runtimes", "/Library/Developer/CoreSimulator", Developer, Run("xcrun simctl runtime delete --unusable"), Option::None),
    ("iOS Simulator runtime images", "/System/Library/AssetsV2/com_apple_MobileAsset_iOSSimulatorRuntime", Developer, Run("xcrun simctl runtime delete --unusable"), Some("xcrun simctl runtime list")),
    ("Metal toolchain images", "/System/Library/AssetsV2/com_apple_MobileAsset_MetalToolchain", Developer, None, Some("xcodebuild -showComponent MetalToolchain")),
    ("Android emulators", "~/.android/avd", Developer, REMOVE, Option::None),
    ("Android system images", "~/Library/Android/sdk/system-images", Developer, REMOVE, Option::None),
    ("Ollama models", "~/.ollama/models", Developer, REMOVE, Option::None),
    ("Rust toolchains", "~/.rustup", Developer, None, Option::None),
    ("Node versions (fnm)", "~/.local/share/fnm", Developer, None, Option::None),
    ("Python versions (uv)", "~/.local/share/uv/python", Developer, None, Option::None),
    ("mise tool installs", "~/.local/share/mise/installs", Developer, None, Option::None),
    ("mise downloads cache", "~/.local/share/mise/downloads", Caches, REMOVE, Option::None),
    ("asdf tool installs", "~/.asdf/installs", Developer, None, Option::None),
    ("pipx tool environments", "~/.local/pipx/venvs", Developer, None, Option::None),
    ("Claude", "~/Library/Application Support/Claude", AppData, None, Option::None),
    ("Telegram", "~/Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram", AppData, None, Option::None),
    ("Docker", "~/Library/Containers/com.docker.docker", AppData, Run(DOCKER_PRUNE), Option::None),
    ("OrbStack", "~/Library/Group Containers/HUAQ24HBR6.dev.orbstack", AppData, Run(DOCKER_PRUNE), Option::None),
    ("Colima", "~/.colima", AppData, Run(DOCKER_PRUNE), Option::None),
    ("Lima virtual machines", "~/.lima", AppData, None, Option::None),
    ("Podman machines", "~/.local/share/containers/podman/machine", AppData, None, Option::None),
    ("Rancher Desktop", "~/Library/Application Support/rancher-desktop/lima", AppData, None, Option::None),
    ("Delta Chat", "~/Library/Containers/chat.delta.desktop.electron", AppData, None, Option::None),
    ("iOS device backups", "~/Library/Application Support/MobileSync", AppData, None, Option::None),
    ("Spotlight document embeddings", "~/Library/Metadata/CoreSpotlight/DocumentProcessing", AppData, None, Some("sudo mdutil -E /")),
    ("Logitech G HUB cache", "/Library/Application Support/Logi/LGHUB/cache", AppData, None, Some("sudo rm -rf '/Library/Application Support/Logi/LGHUB/cache/'*")),
    ("Logi Options+ cache", "/Library/Application Support/Logi/LogiOptionsPlus/cache", AppData, None, Some("sudo rm -rf '/Library/Application Support/Logi/LogiOptionsPlus/cache/'*")),
    ("Downloads", "~/Downloads", Personal, None, Option::None),
    ("Photos Library", "~/Pictures/Photos Library.photoslibrary", Personal, None, Option::None),
    ("Screenshots", "~/Pictures/Screenshots", Personal, None, Option::None),
    ("Desktop", "~/Desktop", Personal, None, Option::None),
    ("Movies", "~/Movies", Personal, None, Option::None),
] }

#[rustfmt::skip]
fn linux() -> Vec<Row> { vec![
    ("User caches", "~/.cache", Caches, EMPTY, Option::None),
    ("Trash", "~/.local/share/Trash", Caches, TRASH, Option::None),
    ("npm cache", "~/.npm", Caches, Run("npm cache clean --force"), Option::None),
    ("Bun install cache", "~/.bun/install/cache", Caches, Run("bun pm cache rm"), Option::None),
    ("pnpm store", "~/.local/share/pnpm/store", Caches, Run("pnpm store prune"), Option::None),
    ("Yarn cache", "~/.cache/yarn", Caches, REMOVE, Option::None),
    ("Yarn cache (Berry)", "~/.yarn/berry/cache", Caches, REMOVE, Option::None),
    ("pip cache", "~/.cache/pip", Caches, Run("pip3 cache purge"), Option::None),
    ("uv cache", "~/.cache/uv", Caches, Run("uv cache prune"), Option::None),
    ("Poetry environments", "~/.cache/pypoetry/virtualenvs", Developer, REMOVE, Option::None),
    ("Composer cache", "~/.cache/composer", Caches, Run("composer clear-cache"), Option::None),
    ("Deno cache", "~/.cache/deno", Caches, Run("deno clean"), Option::None),
    ("Go build cache", "~/.cache/go-build", Caches, Run("go clean -cache"), Option::None),
    ("Go module cache", "~/go/pkg", Caches, Run("go clean -modcache -cache"), Option::None),
    ("ccache", "~/.cache/ccache", Caches, Run("ccache --clear"), Option::None),
    ("Bazel output", "~/.cache/bazel", Caches, REMOVE, Option::None),
    ("JetBrains caches", "~/.cache/JetBrains", Caches, REMOVE, Option::None),
    ("Playwright browsers", "~/.cache/ms-playwright", Caches, REMOVE, Option::None),
    ("Puppeteer browsers", "~/.cache/puppeteer", Caches, REMOVE, Option::None),
    ("Hugging Face models", "~/.cache/huggingface", Developer, REMOVE, Option::None),
    ("PyTorch models", "~/.cache/torch", Developer, REMOVE, Option::None),
    ("Gradle caches", "~/.gradle/caches", Caches, REMOVE, Option::None),
    ("Gradle wrapper downloads", "~/.gradle/wrapper/dists", Caches, REMOVE, Option::None),
    ("Maven repository", "~/.m2/repository", Developer, REMOVE, Option::None),
    ("NuGet packages", "~/.nuget/packages", Caches, Run("dotnet nuget locals all --clear"), Option::None),
    ("Cargo registry", "~/.cargo/registry", Caches, EMPTY, Option::None),
    ("mise downloads cache", "~/.local/share/mise/downloads", Caches, REMOVE, Option::None),
    ("Steam shader cache", "~/.local/share/Steam/steamapps/shadercache", Caches, REMOVE, Option::None),
    ("Homebrew", "/home/linuxbrew/.linuxbrew", Developer, Run("brew cleanup -s --prune=all"), Option::None),
    ("Android emulators", "~/.android/avd", Developer, REMOVE, Option::None),
    ("Android system images", "~/Android/Sdk/system-images", Developer, REMOVE, Option::None),
    ("Ollama models", "~/.ollama/models", Developer, REMOVE, Option::None),
    ("Ollama models (system service)", "/usr/share/ollama/.ollama/models", Developer, None, Some("ollama list")),
    ("Rust toolchains", "~/.rustup", Developer, None, Some("rustup toolchain list")),
    ("Node versions (nvm)", "~/.nvm/versions", Developer, None, Option::None),
    ("Node versions (fnm)", "~/.local/share/fnm", Developer, None, Option::None),
    ("Python versions (uv)", "~/.local/share/uv/python", Developer, None, Option::None),
    ("Python versions (pyenv)", "~/.pyenv/versions", Developer, None, Option::None),
    ("mise tool installs", "~/.local/share/mise/installs", Developer, None, Option::None),
    ("System log", "/var/log/journal", Developer, None, Some("sudo journalctl --vacuum-size=200M")),
    ("Downloaded packages (apt)", "/var/cache/apt/archives", Developer, None, Some("sudo apt-get clean")),
    ("Downloaded packages (pacman)", "/var/cache/pacman/pkg", Developer, None, Some("sudo paccache -r")),
    ("Downloaded packages (dnf)", "/var/cache/libdnf5", Developer, None, Some("sudo dnf clean all")),
    ("Snap apps", "/var/lib/snapd", Developer, None, Some("sudo snap set system refresh.retain=2")),
    ("Flatpak apps", "/var/lib/flatpak", Developer, None, Some("flatpak uninstall --unused")),
    ("Nix store", "/nix/store", Developer, None, Some("sudo nix-collect-garbage -d")),
    ("Docker", "/var/lib/docker", AppData, Run(DOCKER_PRUNE), Option::None),
    ("Docker (rootless)", "~/.local/share/docker", AppData, Run(DOCKER_PRUNE), Option::None),
    ("Podman", "~/.local/share/containers/storage", AppData, None, Some("podman system prune")),
    ("Steam games", "~/.local/share/Steam/steamapps/common", AppData, None, Option::None),
    ("Virtual machines", "~/.local/share/libvirt", AppData, None, Option::None),
    ("Virtual machines (Boxes)", "~/.local/share/gnome-boxes", AppData, None, Option::None),
    ("Flatpak app data", "~/.var/app", AppData, None, Option::None),
    ("Snap app data", "~/snap", AppData, None, Option::None),
    ("Downloads", "~/Downloads", Personal, None, Option::None),
    ("Pictures", "~/Pictures", Personal, None, Option::None),
    ("Desktop", "~/Desktop", Personal, None, Option::None),
    ("Videos", "~/Videos", Personal, None, Option::None),
] }

#[rustfmt::skip]
fn windows() -> Vec<Row> { vec![
    ("Temporary files", "~/AppData/Local/Temp", Caches, EMPTY, Option::None),
    ("Recycle Bin", "C:/$Recycle.Bin", Caches, TRASH, Option::None),
    ("Windows web cache", "~/AppData/Local/Microsoft/Windows/INetCache", Caches, EMPTY, Option::None),
    ("Crash dumps", "~/AppData/Local/CrashDumps", Caches, REMOVE, Option::None),
    ("DirectX shader cache", "~/AppData/Local/D3DSCache", Caches, EMPTY, Option::None),
    ("NVIDIA shader cache", "~/AppData/Local/NVIDIA/DXCache", Caches, EMPTY, Option::None),
    ("npm cache", "~/AppData/Local/npm-cache", Caches, Run("npm cache clean --force"), Option::None),
    ("Bun install cache", "~/.bun/install/cache", Caches, Run("bun pm cache rm"), Option::None),
    ("pnpm store", "~/AppData/Local/pnpm/store", Caches, Run("pnpm store prune"), Option::None),
    ("Yarn cache", "~/AppData/Local/Yarn/Cache", Caches, REMOVE, Option::None),
    ("pip cache", "~/AppData/Local/pip/cache", Caches, Run("pip cache purge"), Option::None),
    ("uv cache", "~/AppData/Local/uv/cache", Caches, Run("uv cache prune"), Option::None),
    ("Go build cache", "~/AppData/Local/go-build", Caches, Run("go clean -cache"), Option::None),
    ("Go module cache", "~/go/pkg", Caches, Run("go clean -modcache -cache"), Option::None),
    ("NuGet packages", "~/.nuget/packages", Caches, Run("dotnet nuget locals all --clear"), Option::None),
    ("NuGet download cache", "~/AppData/Local/NuGet/v3-cache", Caches, REMOVE, Option::None),
    ("Cargo registry", "~/.cargo/registry", Caches, EMPTY, Option::None),
    ("Gradle caches", "~/.gradle/caches", Caches, REMOVE, Option::None),
    ("Gradle wrapper downloads", "~/.gradle/wrapper/dists", Caches, REMOVE, Option::None),
    ("Playwright browsers", "~/AppData/Local/ms-playwright", Caches, REMOVE, Option::None),
    ("Cypress versions", "~/AppData/Local/Cypress/Cache", Caches, REMOVE, Option::None),
    ("Scoop downloads", "~/scoop/cache", Caches, Run("scoop cache rm *"), Option::None),
    ("Maven repository", "~/.m2/repository", Developer, REMOVE, Option::None),
    ("Hugging Face models", "~/.cache/huggingface", Developer, REMOVE, Option::None),
    ("Ollama models", "~/.ollama/models", Developer, REMOVE, Option::None),
    ("Android emulators", "~/.android/avd", Developer, REMOVE, Option::None),
    ("Android system images", "~/AppData/Local/Android/Sdk/system-images", Developer, REMOVE, Option::None),
    ("Rust toolchains", "~/.rustup", Developer, None, Some("rustup toolchain list")),
    ("Windows Update downloads", "C:/Windows/SoftwareDistribution/Download", Developer, None, Some("cleanmgr")),
    ("Component store", "C:/Windows/WinSxS", Developer, None, Some("DISM /Online /Cleanup-Image /StartComponentCleanup")),
    ("Previous Windows version", "C:/Windows.old", Developer, None, Some("cleanmgr")),
    ("Docker", "~/AppData/Local/Docker", AppData, Run(DOCKER_PRUNE), Option::None),
    ("Linux distributions (WSL)", "~/AppData/Local/wsl", AppData, None, Some("wsl --list --verbose")),
    ("iPhone and iPad backups", "~/AppData/Roaming/Apple Computer/MobileSync", AppData, None, Option::None),
    ("Store apps' data", "~/AppData/Local/Packages", AppData, None, Option::None),
    ("Downloads", "~/Downloads", Personal, None, Option::None),
    ("Pictures", "~/Pictures", Personal, None, Option::None),
    ("Desktop", "~/Desktop", Personal, None, Option::None),
    ("Videos", "~/Videos", Personal, None, Option::None),
] }

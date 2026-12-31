//! Linux: the XDG folders, Flatpak, Snap and what package managers keep.

use super::*;
use Kind::{AppSupport, Download, Log, UserData};

const INDEXES: &str = "The IDE builds them again when you open a project.";
const JETBRAINS: [&str; 11] = [
    "JetBrains",
    "idea",
    "pycharm",
    "webstorm",
    "goland",
    "clion",
    "rider",
    "rustrover",
    "phpstorm",
    "rubymine",
    "datagrip",
];

pub(super) fn entries() -> Vec<Entry> {
    let mut all = shared_developer_tools();
    all.extend(chromium(
        "chrome",
        "Chrome",
        ".config/google-chrome",
        Some(".cache/google-chrome"),
        &["google-chrome", "chrome"],
    ));
    all.extend(chromium(
        "chromium",
        "Chromium",
        ".config/chromium",
        Some(".cache/chromium"),
        &["chromium", "chromium-browser"],
    ));
    all.extend(chromium(
        "brave",
        "Brave",
        ".config/BraveSoftware/Brave-Browser",
        Some(".cache/BraveSoftware"),
        &["brave", "brave-browser"],
    ));
    all.extend(chromium(
        "edge",
        "Edge",
        ".config/microsoft-edge",
        Some(".cache/microsoft-edge"),
        &["msedge", "microsoft-edge"],
    ));
    all.extend(chromium("vivaldi", "Vivaldi", ".config/vivaldi", Some(".cache/vivaldi"), &["vivaldi", "vivaldi-bin"]));
    for (id, app, root, owners) in [
        ("vscode", "VS Code", ".config/Code", &["code", "Visual Studio Code"][..]),
        ("vscodium", "VSCodium", ".config/VSCodium", &["codium", "vscodium"]),
        ("cursor", "Cursor", ".config/Cursor", &["cursor"]),
        ("slack", "Slack", ".config/Slack", &["slack"]),
        ("discord", "Discord", ".config/discord", &["Discord", "discord"]),
        ("signal", "Signal", ".config/Signal", &["signal-desktop", "Signal"]),
        ("element", "Element", ".config/Element", &["element-desktop", "Element"]),
        ("obsidian", "Obsidian", ".config/obsidian", &["obsidian"]),
        ("spotify.config", "Spotify", ".config/spotify", &["spotify"]),
        ("teams", "Teams", ".config/teams-for-linux", &["teams-for-linux"]),
        ("claude.desktop", "Claude", ".config/Claude", &["claude-desktop", "Claude"]),
        ("t3code.v2", "T3 Code", ".config/t3code-v2", &["t3code", "T3 Code"]),
    ] {
        all.extend(electron(id, app, root, owners));
    }
    all.extend([
        // MARK: Any app
        cache("app.cache", "App cache", ".cache/*", "The app rebuilds it when it needs it.").quit_first(),
        cache("flatpak.app-cache", "Flatpak app cache", ".var/app/*/cache", "The app rebuilds it when it needs it.")
            .quit_first(),
        protected(
            "flatpak.app-data",
            "A Flatpak app's data",
            ".var/app/*",
            AppSupport,
            "Settings, sign-ins and anything the app saved.",
        )
        .guidance("flatpak uninstall --delete-data removes an app with its data."),
        cache("snap.app-cache", "Snap app cache", "snap/*/common/.cache", "The app rebuilds it when it needs it.")
            .quit_first(),
        protected(
            "snap.app-data",
            "A Snap app's data",
            "snap/*",
            AppSupport,
            "Settings, sign-ins and anything the app saved.",
        )
        .guidance("snap remove --purge removes an app with its data."),
        cache(
            "thumbnails",
            "Thumbnails",
            ".cache/thumbnails",
            "Small previews of your files. The file manager makes them again.",
        ),
        cache(
            "mesa.shaders",
            "Graphics shader cache",
            ".cache/mesa_shader_cache*",
            "Games and apps compile shaders again as they run.",
        ),
        cache(
            "nvidia.shaders",
            "NVIDIA shader cache",
            ".cache/nvidia",
            "Games and apps compile shaders again as they run.",
        ),
        cache(
            "nvidia.gl-cache",
            "NVIDIA shader cache",
            ".nv/GLCache",
            "Games and apps compile shaders again as they run.",
        ),
        cache("fontconfig", "Font cache", ".cache/fontconfig", "Rebuilt the next time an app lists fonts."),
        protected(
            "tracker.index",
            "The desktop's search index",
            ".cache/tracker3",
            Kind::System,
            "What desktop search knows about your files. The indexer is always running.",
        ),
        protected(
            "tinysparql.index",
            "The desktop's search index",
            ".cache/localsearch3",
            Kind::System,
            "What desktop search knows about your files. The indexer is always running.",
        ),
        cache("ibus", "Input method cache", ".cache/ibus", "Rebuilt at the next login.").quit_first(),
        // MARK: Developer tools
        review(
            "claude.vm-bundles",
            "Claude's Linux VM image",
            ".config/Claude/vm_bundles",
            Download,
            "The Linux virtual machine Claude downloads to run tasks. Claude downloads it again the next time a task needs it.",
        )
        .inside(Level::Blocked)
        .owners(&["claude-desktop", "Claude"]),
        cache("npm.cache", "npm cache", ".npm", "Packages npm downloaded. The next install downloads what it needs.")
            .command("npm cache clean --force"),
        cache(
            "pnpm.store",
            "pnpm store",
            ".local/share/pnpm/store",
            "Packages pnpm keeps for every project. The next install downloads what it needs.",
        )
        .command("pnpm store prune"),
        cache("yarn.cache", "Yarn cache", ".cache/yarn", "Packages Yarn downloaded."),
        cache(
            "pip.cache",
            "pip cache",
            ".cache/pip",
            "Packages pip downloaded. The next install downloads what it needs.",
        )
        .command("pip3 cache purge"),
        cache(
            "uv.cache",
            "uv cache",
            ".cache/uv",
            "Packages and Python builds uv downloaded. The next sync downloads what it needs.",
        )
        .command("uv cache prune"),
        cache("poetry.cache", "Poetry cache", ".cache/pypoetry/cache", "Packages Poetry downloaded."),
        review(
            "poetry.environments",
            "Poetry environments",
            ".cache/pypoetry/virtualenvs",
            Download,
            "Your projects' virtual environments. poetry install makes one again.",
        ),
        cache("go.build", "Go build cache", ".cache/go-build", "The next build compiles again.")
            .command("go clean -cache"),
        cache("composer.cache", "Composer cache", ".cache/composer", "Packages Composer downloaded.")
            .command("composer clear-cache"),
        cache("deno.cache", "Deno cache", ".cache/deno", "Modules Deno downloaded and compiled.").command("deno clean"),
        cache("ccache", "ccache", ".cache/ccache", "Compiled objects kept to speed up C and C++ builds.")
            .command("ccache --clear"),
        cache("sccache", "sccache", ".cache/sccache", "Compiled objects kept to speed up builds."),
        cache("bazel", "Bazel output", ".cache/bazel", "Build output and downloads. The next build makes them again.")
            .quit_first()
            .owners(&["bazel"]),
        cache("zig.cache", "Zig cache", ".cache/zig", "Compiled code Zig keeps. The next build makes it again."),
        cache(
            "playwright",
            "Playwright browsers",
            ".cache/ms-playwright",
            "Browsers Playwright downloaded. npx playwright install downloads them again.",
        ),
        cache(
            "electron.cache",
            "Electron downloads",
            ".cache/electron",
            "Electron builds downloaded while installing packages.",
        ),
        cache(
            "node-gyp",
            "node-gyp headers",
            ".cache/node-gyp",
            "Node.js headers for building native modules. Downloaded again when needed.",
        ),
        cache(
            "typescript",
            "TypeScript type downloads",
            ".cache/typescript",
            "Types editors downloaded for JavaScript projects.",
        ),
        cache(
            "vscode.cpptools",
            "C++ IntelliSense cache",
            ".cache/vscode-cpptools",
            "Rebuilt when you open a C or C++ project.",
        )
        .owners(&["code"])
        .quit_first(),
        review(
            "jetbrains.system",
            "JetBrains caches and Local History",
            ".cache/JetBrains",
            Kind::Cache,
            "Indexes and caches come back, but Local History doesn't, and it can hold code you never committed.",
        )
        .owners(&JETBRAINS),
        cache("jetbrains.cache", "JetBrains caches", ".cache/JetBrains/*/caches", INDEXES)
            .quit_first()
            .owners(&JETBRAINS),
        cache("jetbrains.index", "JetBrains indexes", ".cache/JetBrains/*/index", INDEXES)
            .quit_first()
            .owners(&JETBRAINS),
        cache("android-studio.cache", "Android Studio caches", ".cache/Google/AndroidStudio*/caches", INDEXES)
            .quit_first()
            .owners(&["Android Studio", "studio"]),
        cache("android-studio.index", "Android Studio indexes", ".cache/Google/AndroidStudio*/index", INDEXES)
            .quit_first()
            .owners(&["Android Studio", "studio"]),
        synced("rclone.cache", "rclone's cache", ".cache/rclone", "It can hold files rclone hasn't uploaded yet."),
        synced(
            "onedriver.cache",
            "onedriver's files",
            ".cache/onedriver",
            "It can hold changes onedriver hasn't uploaded yet.",
        ),
        Entry {
            older_versions_safe: true,
            ..protected(
                "jetbrains.config",
                "JetBrains settings",
                ".config/JetBrains/*",
                AppSupport,
                "Your IDE settings and plugins.",
            )
        },
        review(
            "nvm.versions",
            "Node versions (nvm)",
            ".nvm/versions",
            Download,
            "Installed Node versions with their global packages.",
        )
        .guidance("Remove one with nvm uninstall."),
        cache("nvm.cache", "nvm downloads", ".nvm/.cache", "Node archives nvm downloaded."),
        review("fnm.versions", "Node versions (fnm)", ".local/share/fnm", Download, "Installed Node versions.")
            .guidance("Remove one with fnm uninstall."),
        review("uv.python", "Python versions (uv)", ".local/share/uv/python", Download, "Installed Python versions.")
            .guidance("Remove one with uv python uninstall."),
        review(
            "pyenv.versions",
            "Python versions (pyenv)",
            ".pyenv/versions",
            Download,
            "Installed Python versions with their packages.",
        )
        .guidance("Remove one with pyenv uninstall."),
        review(
            "mise.installs",
            "mise tool installs",
            ".local/share/mise/installs",
            Download,
            "Installed tool versions.",
        )
        .guidance("mise prune removes the ones no project uses."),
        cache("mise.downloads", "mise downloads", ".local/share/mise/downloads", "Archives of tools mise installed."),
        review(
            "android.system-images",
            "Android system images",
            "Android/Sdk/system-images",
            Download,
            "Android versions for the emulator. The SDK Manager downloads one again.",
        ),
        review(
            "android.ndk",
            "Android NDK version",
            "Android/Sdk/ndk/*",
            Download,
            "Projects can ask for one exact version. The SDK Manager downloads it again.",
        ),
        review(
            "android.build-tools",
            "Android build-tools version",
            "Android/Sdk/build-tools/*",
            Download,
            "Projects can ask for one exact version. The SDK Manager downloads it again.",
        ),
        protected(
            "podman.storage",
            "Podman images and containers",
            ".local/share/containers/storage",
            UserData,
            "Every image, container and volume. Removing files here breaks Podman.",
        )
        .guidance("podman system prune removes what no container uses."),
        protected(
            "docker.rootless",
            "Docker images and containers",
            ".local/share/docker",
            UserData,
            "Every image, container and volume. Removing files here breaks Docker.",
        )
        .guidance("docker system prune removes what no container uses."),
        protected(
            "nix.profile",
            "Nix profile",
            ".local/state/nix",
            Kind::System,
            "Which packages your Nix profile uses.",
        )
        .guidance("nix-collect-garbage -d removes old generations."),
        // MARK: Personal data
        cache("trash", "Trash", ".local/share/Trash", "Files you already threw away.").action(CleanAction::EmptyTrash),
        protected(
            "keyrings",
            "Your keyrings",
            ".local/share/keyrings",
            Kind::System,
            "Saved passwords and keys. They can't be recreated.",
        ),
        protected(
            "kwallet",
            "Your wallet",
            ".local/share/kwalletd",
            Kind::System,
            "Saved passwords and keys. They can't be recreated.",
        ),
        protected(
            "pki",
            "Your certificates",
            ".pki",
            Kind::System,
            "Certificates browsers and apps trust or sign in with.",
        ),
        cache(
            "firefox.cache",
            "Firefox web cache",
            ".cache/mozilla",
            "Firefox fills it again as you browse; pages load a little slower at first.",
        )
        .owners(&["firefox"])
        .quit_first(),
        protected(
            "firefox.profiles",
            "Firefox profiles",
            ".mozilla",
            UserData,
            "Bookmarks, saved passwords, history and add-ons. They don't come back unless you sync.",
        )
        .owners(&["firefox"]),
        protected(
            "firefox.profiles-xdg",
            "Firefox profiles",
            ".config/mozilla",
            UserData,
            "Bookmarks, saved passwords, history and add-ons. They don't come back unless you sync.",
        )
        .owners(&["firefox"]),
        cache("thunderbird.cache", "Thunderbird cache", ".cache/thunderbird", "Thunderbird makes it again.")
            .owners(&["thunderbird"])
            .quit_first(),
        protected(
            "thunderbird.mail",
            "Your mail",
            ".thunderbird",
            UserData,
            "Messages Thunderbird downloaded, and your accounts.",
        )
        .owners(&["thunderbird"]),
        protected(
            "evolution.mail",
            "Your mail",
            ".local/share/evolution",
            UserData,
            "Mail, calendars and contacts kept on this computer.",
        ),
        cache(
            "evolution.cache",
            "Mail downloaded from the server",
            ".cache/evolution",
            "Evolution downloads it again.",
        )
        .owners(&["evolution"])
        .quit_first(),
        cache(
            "telegram.media",
            "Telegram's cached media",
            ".local/share/TelegramDesktop/tdata/user_data/cache",
            "Photos and videos from chats, kept in Telegram's cloud. They download again when you open them.",
        )
        .owners(&["telegram-desktop", "Telegram"])
        .quit_first(),
        cache(
            "telegram.media-cache",
            "Telegram's cached media",
            ".local/share/TelegramDesktop/tdata/user_data/media_cache",
            "Photos and videos from chats, kept in Telegram's cloud. They download again when you open them.",
        )
        .owners(&["telegram-desktop", "Telegram"])
        .quit_first(),
        protected(
            "telegram.data",
            "Telegram's data",
            ".local/share/TelegramDesktop",
            UserData,
            "Your sign-in, settings and local data. Removing it signs you out.",
        )
        .owners(&["telegram-desktop", "Telegram"]),
        cache(
            "spotify.cache",
            "Spotify cache",
            ".cache/spotify",
            "Songs Spotify kept to play again without downloading.",
        )
        .owners(&["spotify"])
        .quit_first(),
        review(
            "steam.games",
            "A Steam game",
            ".local/share/Steam/steamapps/common/*",
            Download,
            "Steam downloads it again. Saves outside Steam Cloud can be lost.",
        )
        .owners(&["steam"])
        .guidance("Uninstall games in Steam so your library stays right."),
        cache(
            "steam.shaders",
            "Steam shader cache",
            ".local/share/Steam/steamapps/shadercache",
            "Steam downloads or compiles shaders again.",
        )
        .owners(&["steam"])
        .quit_first(),
        cache(
            "steam.downloading",
            "Steam downloads in progress",
            ".local/share/Steam/steamapps/downloading",
            "Unfinished downloads and updates start over.",
        )
        .owners(&["steam"])
        .quit_first(),
        protected("steam.data", "Steam's data", ".local/share/Steam", AppSupport, "Games, saves and settings.")
            .guidance("Uninstall games in Steam."),
        protected(
            "flatpak.user",
            "Flatpak apps",
            ".local/share/flatpak",
            Kind::System,
            "Apps installed for your account.",
        )
        .guidance("flatpak uninstall --unused removes runtimes nothing needs."),
        protected(
            "gnome.boxes",
            "Virtual machines",
            ".local/share/gnome-boxes",
            UserData,
            "Virtual machine disks with everything in them.",
        )
        .guidance("Delete machines in Boxes."),
        protected(
            "libvirt",
            "Virtual machines",
            ".local/share/libvirt",
            UserData,
            "Virtual machine disks with everything in them.",
        )
        .guidance("Delete machines in Virtual Machine Manager."),
        synced("dropbox.data", "Dropbox's sync data", ".dropbox", "Dropbox's account link and sync database."),
        synced(
            "dropbox.cache",
            "Dropbox's cache",
            "Dropbox/.dropbox.cache",
            "Files Dropbox is in the middle of syncing. Dropbox empties it on its own.",
        ),
        synced(
            "nextcloud.data",
            "Nextcloud's sync data",
            ".local/share/Nextcloud",
            "Nextcloud's record of what's synced.",
        ),
        entry(
            "xsession-errors",
            "Desktop session log",
            ".xsession-errors",
            Log,
            Level::Blocked,
            "The running desktop writes to it. It starts over at the next login.",
        ),
        // MARK: The system's, for "What is this?" and its guidance
        protected("system.journal", "The system log", "/var/log/journal", Log, "What services and the kernel logged.")
            .guidance("sudo journalctl --vacuum-size=200M keeps the newest 200 MB."),
        protected(
            "system.apt",
            "Downloaded packages",
            "/var/cache/apt",
            Kind::Cache,
            "Packages apt downloaded to install them.",
        )
        .guidance("sudo apt-get clean removes them."),
        protected(
            "system.dnf",
            "Package lists and downloads",
            "/var/cache/libdnf5",
            Kind::Cache,
            "What dnf downloaded.",
        )
        .guidance("sudo dnf clean all removes it."),
        protected("system.dnf4", "Package lists and downloads", "/var/cache/dnf", Kind::Cache, "What dnf downloaded.")
            .guidance("sudo dnf clean all removes it."),
        protected(
            "system.pacman",
            "Downloaded packages",
            "/var/cache/pacman",
            Kind::Cache,
            "Every package version pacman downloaded.",
        )
        .guidance("sudo paccache -r keeps the last three versions."),
        protected(
            "system.docker",
            "Docker images and containers",
            "/var/lib/docker",
            UserData,
            "Every image, container and volume.",
        )
        .guidance("docker system prune removes what no container uses."),
        protected(
            "system.containers",
            "Podman images and containers",
            "/var/lib/containers",
            UserData,
            "Every image, container and volume.",
        )
        .guidance("sudo podman system prune removes what no container uses."),
        protected("system.flatpak", "Flatpak apps", "/var/lib/flatpak", Kind::System, "Apps installed for everyone.")
            .guidance("flatpak uninstall --unused removes runtimes nothing needs."),
        protected(
            "system.snap",
            "Snap apps",
            "/var/lib/snapd",
            Kind::System,
            "Installed apps and up to two older versions of each.",
        )
        .guidance("sudo snap set system refresh.retain=2 keeps fewer versions."),
        protected(
            "system.coredumps",
            "Crash dumps",
            "/var/lib/systemd/coredump",
            Log,
            "Memory of programs that crashed. systemd removes old ones on its own.",
        ),
        protected("system.nix", "The Nix store", "/nix", Kind::System, "Every installed package version.")
            .guidance("sudo nix-collect-garbage -d removes old generations."),
    ]);
    all
}

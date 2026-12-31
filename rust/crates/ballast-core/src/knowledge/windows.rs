//! Windows: AppData, and what package managers and games keep.

use super::*;
use Kind::{AppSupport, Download, Log, UserData};

pub(super) fn entries() -> Vec<Entry> {
    let mut all = shared_developer_tools();
    for (id, browser, root, owners) in [
        ("chrome", "Chrome", "AppData/Local/Google/Chrome/User Data", &["chrome"][..]),
        ("edge", "Edge", "AppData/Local/Microsoft/Edge/User Data", &["msedge"]),
        ("brave", "Brave", "AppData/Local/BraveSoftware/Brave-Browser/User Data", &["brave"]),
        ("vivaldi", "Vivaldi", "AppData/Local/Vivaldi/User Data", &["vivaldi"]),
        ("arc", "Arc", "AppData/Local/Packages/TheBrowserCompany.Arc_*/LocalCache/Local/Arc/User Data", &["Arc"]),
    ] {
        all.extend(chromium(id, browser, root, None, owners));
    }
    for (id, app, root, owners) in [
        ("vscode", "VS Code", "AppData/Roaming/Code", &["Code"][..]),
        ("cursor", "Cursor", "AppData/Roaming/Cursor", &["Cursor"]),
        ("slack", "Slack", "AppData/Roaming/Slack", &["slack"]),
        ("discord", "Discord", "AppData/Roaming/discord", &["Discord"]),
        ("signal", "Signal", "AppData/Roaming/Signal", &["Signal"]),
        ("obsidian", "Obsidian", "AppData/Roaming/obsidian", &["Obsidian"]),
        ("teams.classic", "Teams (classic)", "AppData/Roaming/Microsoft/Teams", &["Teams"]),
        ("claude.desktop", "Claude", "AppData/Roaming/Claude", &["claude"]),
        ("t3code.v2", "T3 Code", "AppData/Roaming/t3code-v2", &["t3code", "T3 Code"]),
    ] {
        all.extend(electron(id, app, root, owners));
    }
    all.extend([
        // MARK: AI tools
        claude_machine("claude.vm-bundles", "AppData/Roaming/Claude/vm_bundles", &["claude"]),
        claude_machine(
            "claude.vm-bundles.store",
            "AppData/Local/Packages/Claude_*/LocalCache/Roaming/Claude/vm_bundles",
            &["claude"],
        ),
        older_versions(
            "cursor.agent-versions.local",
            "Cursor Agent CLI version",
            "AppData/Local/cursor-agent/versions/*",
            CURSOR_AGENT,
        )
        .owners(&["Cursor"]),
        cache(
            "android-studio.index",
            "Android Studio indexes",
            "AppData/Local/Google/AndroidStudio*/index",
            "The IDE builds them again when you open a project.",
        )
        .quit_first()
        .owners(&["Android Studio", "studio64", "studio"]),
        // MARK: Windows and any app
        cache(
            "windows.temp",
            "Temporary files",
            "AppData/Local/Temp",
            "Files apps and installers left behind. What's in use stays.",
        )
        .action(CleanAction::Contents)
        .inside(Level::Caution),
        cache(
            "windows.inetcache",
            "Windows web cache",
            "AppData/Local/Microsoft/Windows/INetCache",
            "Web content apps downloaded.",
        )
        .action(CleanAction::Contents),
        protected(
            "outlook.attachments",
            "Attachments opened in Outlook",
            "AppData/Local/Microsoft/Windows/INetCache/Content.Outlook",
            UserData,
            "An attachment you opened, changed and saved is only in here.",
        )
        .guidance("Copy what you need to another folder first."),
        synced(
            "office.unsaved",
            "Office's upload queue",
            "AppData/Local/Microsoft/Office/*/OfficeFileCache*",
            "Changes to shared documents that may not have been uploaded yet.",
        ),
        synced(
            "onenote.cache",
            "OneNote's notebooks",
            "AppData/Local/Microsoft/OneNote",
            "Notes that may not have synced yet.",
        ),
        cache(
            "windows.wer",
            "Crash reports",
            "AppData/Local/Microsoft/Windows/WER",
            "Reports about apps that crashed.",
        ),
        cache(
            "windows.crashdumps",
            "Crash dumps",
            "AppData/Local/CrashDumps",
            "Memory of apps that crashed. Only useful to whoever debugs them.",
        ),
        cache(
            "windows.d3d",
            "DirectX shader cache",
            "AppData/Local/D3DSCache",
            "Games and apps compile shaders again as they run.",
        )
        .action(CleanAction::Contents),
        cache(
            "nvidia.shaders",
            "NVIDIA shader cache",
            "AppData/Local/NVIDIA/DXCache",
            "Games compile shaders again as they run.",
        )
        .action(CleanAction::Contents),
        cache(
            "nvidia.gl-cache",
            "NVIDIA shader cache",
            "AppData/Local/NVIDIA/GLCache",
            "Games compile shaders again as they run.",
        )
        .action(CleanAction::Contents),
        cache(
            "amd.shaders",
            "AMD shader cache",
            "AppData/Local/AMD/DxCache",
            "Games compile shaders again as they run.",
        )
        .action(CleanAction::Contents),
        cache(
            "app.electron-updater",
            "App update download",
            "AppData/Local/*-updater",
            "An installer an app downloaded to update itself. Downloaded again when it's needed.",
        )
        .quit_first(),
        cache(
            "app.store-cache",
            "Store app cache",
            "AppData/Local/Packages/*/LocalCache/Local/Temp",
            "The app makes it again.",
        )
        .quit_first(),
        cache(
            "app.store-temp",
            "Store app temporary files",
            "AppData/Local/Packages/*/TempState",
            "The app makes them again.",
        )
        .quit_first(),
        cache(
            "app.store-web-cache",
            "Store app web cache",
            "AppData/Local/Packages/*/AC/INetCache",
            "The app downloads it again.",
        )
        .quit_first(),
        protected(
            "app.store-data",
            "A Store app's data",
            "AppData/Local/Packages/*",
            AppSupport,
            "Settings, sign-ins and anything the app saved.",
        )
        .guidance("Reset or uninstall the app in Settings › Apps."),
        protected(
            "wsl.disk",
            "A Linux distribution's disk",
            "AppData/Local/wsl",
            UserData,
            "Everything in your Linux distributions.",
        )
        .guidance("wsl --unregister removes a distribution with all its files."),
        protected(
            "wsl.ubuntu",
            "A Linux distribution's disk",
            "AppData/Local/Packages/CanonicalGroupLimited.*",
            UserData,
            "Everything in that Linux distribution.",
        )
        .guidance("wsl --unregister removes a distribution with all its files."),
        protected(
            "windows.credentials",
            "Your saved credentials",
            "AppData/Roaming/Microsoft/Credentials",
            Kind::System,
            "Saved passwords. They can't be recreated.",
        ),
        protected(
            "windows.protect",
            "Your encryption keys",
            "AppData/Roaming/Microsoft/Protect",
            Kind::System,
            "Without these keys, everything Windows encrypted for you can't be read.",
        ),
        protected(
            "windows.vault",
            "Your saved credentials",
            "AppData/Local/Microsoft/Vault",
            Kind::System,
            "Saved passwords. They can't be recreated.",
        ),
        // MARK: Developer tools
        cache(
            "npm.cache",
            "npm cache",
            "AppData/Local/npm-cache",
            "Packages npm downloaded. The next install downloads what it needs.",
        )
        .command("npm cache clean --force"),
        cache(
            "pnpm.store",
            "pnpm store",
            "AppData/Local/pnpm/store",
            "Packages pnpm keeps for every project. The next install downloads what it needs.",
        )
        .command("pnpm store prune"),
        cache("pnpm.cache", "pnpm cache", "AppData/Local/pnpm-cache", "Package lists pnpm downloaded."),
        cache("yarn.cache", "Yarn cache", "AppData/Local/Yarn/Cache", "Packages Yarn downloaded."),
        cache(
            "pip.cache",
            "pip cache",
            "AppData/Local/pip/cache",
            "Packages pip downloaded. The next install downloads what it needs.",
        )
        .command("pip cache purge"),
        cache(
            "uv.cache",
            "uv cache",
            "AppData/Local/uv/cache",
            "Packages and Python builds uv downloaded. The next sync downloads what it needs.",
        )
        .command("uv cache prune"),
        cache("go.build", "Go build cache", "AppData/Local/go-build", "The next build compiles again.")
            .command("go clean -cache"),
        cache("composer.cache", "Composer cache", "AppData/Local/Composer", "Packages Composer downloaded.")
            .command("composer clear-cache"),
        cache("deno.cache", "Deno cache", "AppData/Local/deno", "Modules Deno downloaded and compiled.")
            .command("deno clean"),
        cache("nuget.http", "NuGet download cache", "AppData/Local/NuGet/v3-cache", "Package lists NuGet downloaded."),
        cache(
            "playwright",
            "Playwright browsers",
            "AppData/Local/ms-playwright",
            "Browsers Playwright downloaded. npx playwright install downloads them again.",
        ),
        cache("cypress.local", "Cypress versions", "AppData/Local/Cypress/Cache", "Cypress apps downloaded for tests."),
        cache(
            "electron.cache",
            "Electron downloads",
            "AppData/Local/electron/Cache",
            "Electron builds downloaded while installing packages.",
        ),
        cache(
            "node-gyp",
            "node-gyp headers",
            "AppData/Local/node-gyp/Cache",
            "Node.js headers for building native modules. Downloaded again when needed.",
        ),
        cache(
            "jetbrains.cache",
            "JetBrains caches",
            "AppData/Local/JetBrains/*/caches",
            "The IDE builds them again when you open a project.",
        )
        .quit_first(),
        cache(
            "jetbrains.index",
            "JetBrains indexes",
            "AppData/Local/JetBrains/*/index",
            "The IDE builds them again when you open a project.",
        )
        .quit_first(),
        Entry {
            older_versions_safe: true,
            ..protected(
                "jetbrains.config",
                "JetBrains settings",
                "AppData/Roaming/JetBrains/*",
                AppSupport,
                "Your IDE settings and plugins.",
            )
        },
        cache(
            "visualstudio.cache",
            "Visual Studio component cache",
            "AppData/Local/Microsoft/VisualStudio/*/ComponentModelCache",
            "Visual Studio makes it again when it starts.",
        )
        .owners(&["devenv"])
        .quit_first(),
        cache(
            "vscode.cpptools",
            "C++ IntelliSense cache",
            "AppData/Local/Microsoft/vscode-cpptools",
            "Rebuilt when you open a C or C++ project.",
        )
        .owners(&["Code"])
        .quit_first(),
        review(
            "android.system-images",
            "Android system images",
            "AppData/Local/Android/Sdk/system-images",
            Download,
            "Android versions for the emulator. The SDK Manager downloads one again.",
        ),
        protected(
            "docker.disk",
            "Docker's disk image",
            "AppData/Local/Docker",
            UserData,
            "Every image, container and volume.",
        )
        .owners(&["Docker Desktop"])
        .guidance("docker system prune removes what no container uses."),
        cache("squirrel.temp", "App update staging", "AppData/Local/SquirrelTemp", "What app installers unpacked."),
        cache("scoop.cache", "Scoop downloads", "scoop/cache", "Installers Scoop downloaded.")
            .command("scoop cache rm *"),
        // MARK: Personal data
        cache(
            "firefox.cache",
            "Firefox web cache",
            "AppData/Local/Mozilla/Firefox/Profiles/*/cache2",
            "Firefox fills it again as you browse; pages load a little slower at first.",
        )
        .owners(&["firefox"])
        .quit_first(),
        protected(
            "firefox.profiles",
            "Firefox profiles",
            "AppData/Roaming/Mozilla",
            UserData,
            "Bookmarks, saved passwords, history and add-ons. They don't come back unless you sync.",
        )
        .owners(&["firefox"]),
        protected(
            "thunderbird.mail",
            "Your mail",
            "AppData/Roaming/Thunderbird",
            UserData,
            "Messages Thunderbird downloaded, and your accounts.",
        )
        .owners(&["thunderbird"]),
        protected(
            "outlook.mail",
            "Your mail",
            "AppData/Local/Microsoft/Outlook",
            UserData,
            "Messages Outlook downloaded. Mail kept only on this computer would be lost.",
        )
        .owners(&["OUTLOOK"]),
        cache(
            "telegram.cache",
            "Telegram's cached media",
            "AppData/Roaming/Telegram Desktop/tdata/user_data/cache",
            "Photos and videos from chats, kept in Telegram's cloud. They download again when you open them.",
        )
        .owners(&["Telegram"])
        .quit_first(),
        cache(
            "telegram.media-cache",
            "Telegram's cached media",
            "AppData/Roaming/Telegram Desktop/tdata/user_data/media_cache",
            "Photos and videos from chats, kept in Telegram's cloud. They download again when you open them.",
        )
        .owners(&["Telegram"])
        .quit_first(),
        protected(
            "telegram.data",
            "Telegram's data",
            "AppData/Roaming/Telegram Desktop",
            UserData,
            "Your sign-in, settings and local data. Removing it signs you out.",
        )
        .owners(&["Telegram"]),
        cache(
            "spotify.cache",
            "Spotify cache",
            "AppData/Local/Spotify/Storage",
            "Songs Spotify kept to play again without downloading.",
        )
        .owners(&["Spotify"])
        .quit_first(),
        cache(
            "spotify.data",
            "Spotify cache",
            "AppData/Local/Spotify/Data",
            "Songs Spotify kept to play again without downloading.",
        )
        .owners(&["Spotify"])
        .quit_first(),
        entry(
            "ios.backup-folder",
            "iPhone and iPad backups",
            "AppData/Roaming/Apple Computer/MobileSync",
            Kind::Backup,
            Level::Blocked,
            "Where iTunes keeps device backups.",
        ),
        review(
            "ios.backup",
            "An iPhone or iPad backup",
            "AppData/Roaming/Apple Computer/MobileSync/Backup/*",
            Kind::Backup,
            "Without it, that device can only be restored from iCloud or a newer backup.",
        )
        .inside(Level::Blocked),
        entry(
            "ios.updates",
            "iPhone software downloads",
            "AppData/Roaming/Apple Computer/iTunes/iPhone Software Updates",
            Kind::Installer,
            Level::Safe,
            "iOS versions iTunes downloaded. It downloads one again when it needs it.",
        )
        .action(CleanAction::Remove),
        synced(
            "onedrive.files",
            "OneDrive",
            "OneDrive",
            "Your OneDrive files. Removing them here deletes them everywhere.",
        )
        .guidance("Use Free up space on files in Explorer."),
        synced(
            "onedrive.business",
            "OneDrive",
            "OneDrive - *",
            "Your OneDrive files. Removing them here deletes them everywhere.",
        )
        .guidance("Use Free up space on files in Explorer."),
        synced(
            "onedrive.data",
            "OneDrive's sync data",
            "AppData/Local/Microsoft/OneDrive",
            "OneDrive's record of what's synced.",
        ),
        synced("dropbox.data", "Dropbox's sync data", "AppData/Local/Dropbox", "Dropbox's record of what's synced."),
        synced(
            "dropbox.cache",
            "Dropbox's cache",
            "Dropbox/.dropbox.cache",
            "Files Dropbox is in the middle of syncing. Dropbox empties it on its own.",
        ),
        synced(
            "drivefs",
            "Google Drive's local files",
            "AppData/Local/Google/DriveFS",
            "Google Drive's cache, including files it hasn't uploaded yet.",
        ),
        synced(
            "icloud.files",
            "iCloud Drive",
            "iCloudDrive",
            "Your iCloud Drive files. Removing them here deletes them everywhere.",
        ),
        protected(
            "bluestacks",
            "Android emulator disks",
            "AppData/Local/BlueStacks*",
            UserData,
            "Apps and data in the emulator.",
        ),
        // MARK: The system's, for "What is this?" and its guidance
        protected(
            "windows.update-cache",
            "Windows Update downloads",
            "C:/Windows/SoftwareDistribution/Download",
            Kind::Cache,
            "Updates Windows downloaded to install them.",
        )
        .guidance("Settings › System › Storage › Temporary files removes them."),
        protected(
            "windows.winsxs",
            "The component store",
            "C:/Windows/WinSxS",
            Kind::System,
            "Every Windows component and what's needed to undo updates.",
        )
        .guidance("DISM /Online /Cleanup-Image /StartComponentCleanup, as administrator, removes old versions."),
        protected(
            "windows.installer",
            "Installers for repair and uninstall",
            "C:/Windows/Installer",
            Kind::System,
            "Without them, apps can't be updated, repaired or uninstalled.",
        ),
        protected(
            "windows.old",
            "The previous Windows version",
            "C:/Windows.old",
            Kind::System,
            "What going back to the previous version needs. Windows removes it after ten days.",
        )
        .guidance("Settings › System › Storage › Temporary files removes it now."),
        protected(
            "windows.system-temp",
            "Windows' temporary files",
            "C:/Windows/Temp",
            Kind::Cache,
            "Temporary files of services and installers.",
        )
        .guidance("Settings › System › Storage › Temporary files removes them."),
        protected("windows.logs", "Windows logs", "C:/Windows/Logs", Log, "What Windows logged while updating."),
        protected(
            "windows.hibernation",
            "The hibernation file",
            "C:/hiberfil.sys",
            Kind::System,
            "Holds memory while the PC sleeps deeply.",
        )
        .guidance("powercfg /h off, as administrator, removes it and turns hibernation off."),
        protected(
            "windows.pagefile",
            "The page file",
            "C:/pagefile.sys",
            Kind::System,
            "Extra memory for Windows. It manages the size itself.",
        ),
        protected(
            "package-cache",
            "Installers for repair and uninstall",
            "C:/ProgramData/Package Cache",
            Kind::System,
            "Visual Studio and others need them to repair or uninstall.",
        ),
    ]);
    all
}

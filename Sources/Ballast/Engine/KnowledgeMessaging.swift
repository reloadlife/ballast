import Foundation

/// Chat and meeting apps. Their caches rebuild; their media may be the
/// only copy, and their databases must be cleaned from inside the app.
enum KnowledgeMessaging {
    private static let slack = ["com.tinyspeck.slackmacgap"]
    private static let discord = ["com.hnc.Discord"]
    private static let teams = ["com.microsoft.teams2"]
    private static let telegram = ["ru.keepcoder.Telegram"]
    private static let whatsapp = ["net.whatsapp.WhatsApp"]
    private static let signal = ["org.whispersystems.signal-desktop"]

    static let entries: [KnowledgeEntry] =
        Knowledge.electron("slack", "Slack", root: "Library/Application Support/Slack", owners: slack,
                           guidance: "Slack › Help › Troubleshooting › Clear Cache and Restart does the same from inside.",
                           extra: [("logs", "logs")])
        + Knowledge.electron("slack.store", "Slack",
                             root: "Library/Containers/com.tinyspeck.slackmacgap/Data/Library/Application Support/Slack",
                             owners: slack,
                             guidance: "Slack › Help › Troubleshooting › Clear Cache and Restart does the same from inside.",
                             extra: [("logs", "logs")])
        + Knowledge.electron("discord", "Discord", root: "Library/Application Support/discord", owners: discord)
        + Knowledge.electron("teams.classic", "Teams (classic)", root: "Library/Application Support/Microsoft/Teams",
                             owners: ["com.microsoft.teams"])
        + Knowledge.electron("signal", "Signal", root: "Library/Application Support/Signal", owners: signal)
        + Knowledge.chromiumCaches("teams", "Teams",
                                   root: "Library/Containers/com.microsoft.teams2/Data/Library/Application Support/Microsoft/MSTeams/EBWebView",
                                   owners: teams)
        + [
            KnowledgeEntry(
                id: "teams.webview", name: "Teams' built-in browser data",
                pathPattern: "Library/Containers/com.microsoft.teams2/Data/Library/Application Support/Microsoft/MSTeams/EBWebView",
                owners: teams, kind: .appSupport, verdict: .caution,
                regenerates: "Teams' cache together with your sign-in. Teams rebuilds the rest, but you have to sign in again."
            ),
            KnowledgeEntry(
                id: "teams.data", name: "Teams' data", pathPattern: "Library/Containers/com.microsoft.teams2",
                owners: teams, kind: .appSupport, verdict: .blocked,
                regenerates: "Teams' settings, sign-in and local chat data."
            ),

            // MARK: Telegram
            KnowledgeEntry(
                id: "telegram.container-tmp", name: "Telegram temporary files",
                pathPattern: "Library/Containers/ru.keepcoder.Telegram/Data/tmp", owners: telegram,
                kind: .cache, verdict: .quitFirst, action: .contents,
                regenerates: "Temporary exports and media previews Telegram left in its container. Telegram recreates what it needs."
            ),
            KnowledgeEntry(
                id: "telegram.lottie", name: "Telegram sticker animation cache",
                pathPattern: "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/*/lottie-animations", owners: telegram,
                kind: .cache, verdict: .quitFirst, action: .remove,
                regenerates: "Cached animated sticker frames. Telegram renders them again on demand."
            ),
            KnowledgeEntry(
                id: "telegram.logs", name: "Telegram logs",
                pathPattern: "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/*/logs", owners: telegram,
                kind: .log, verdict: .quitFirst, action: .remove,
                regenerates: "Diagnostic logs Telegram writes while running."
            ),
            KnowledgeEntry(
                id: "telegram.temp", name: "Telegram shared temp files",
                pathPattern: "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/*/temp", owners: telegram,
                kind: .cache, verdict: .quitFirst, action: .contents,
                regenerates: "Temporary scratch files Telegram writes while running."
            ),
            KnowledgeEntry(
                id: "telegram.wallpapers", name: "Telegram cached wallpapers",
                pathPattern: "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/*/Wallpapers", owners: telegram,
                kind: .cache, verdict: .quitFirst, action: .remove,
                regenerates: "Chat backgrounds Telegram downloaded. It downloads them again when needed."
            ),
            KnowledgeEntry(
                id: "telegram.account-cached", name: "Telegram account cache",
                pathPattern: "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/*/*/cached", owners: telegram,
                kind: .cache, verdict: .quitFirst, action: .remove,
                regenerates: "Account cache files Telegram rebuilds automatically."
            ),
            KnowledgeEntry(
                id: "telegram.sound-cache", name: "Telegram sound cache",
                pathPattern: "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/*/*/loom-plugins/sound-cache", owners: telegram,
                kind: .cache, verdict: .quitFirst, action: .remove,
                regenerates: "Cached audio previews Telegram rebuilds when needed."
            ),
            KnowledgeEntry(
                id: "telegram.accounts-metadata", name: "Telegram sign-in metadata",
                pathPattern: "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/*/accounts-metadata", owners: telegram,
                kind: .userData, verdict: .blocked,
                regenerates: "Account list and session metadata. Removing it signs you out of every Telegram account.",
                guidance: "Manage signed-in accounts inside Telegram."
            ),
            KnowledgeEntry(
                id: "telegram.media", name: "Telegram's downloaded media",
                pathPattern: "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/*/*/postbox/media", owners: telegram,
                kind: .download, verdict: .caution, action: .contents,
                regenerates: "Photos, videos and files Telegram cached from chats. Telegram downloads them again from its servers when you view them.",
                guidance: "Quit Telegram first, or use Telegram › Settings › Data and Storage › Storage Usage › Clear cache."
            ),
            KnowledgeEntry(
                id: "telegram.db", name: "Telegram's local chat database",
                pathPattern: "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram/*/*/postbox/db", owners: telegram,
                kind: .cache, verdict: .caution, insideVerdict: .blocked, action: .remove,
                regenerates: "Telegram's local message cache database (Postbox). Removing it while Telegram is quit resets the cache and re-syncs cloud chats from Telegram's servers on next launch; secret chats and unsent drafts are local only and will be lost.",
                guidance: "Quit Telegram completely before removing. Cloud chats re-sync automatically; secret chats and unsent drafts cannot be recovered."
            ),
            KnowledgeEntry(
                id: "telegram.data", name: "Telegram's chats and media",
                pathPattern: "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram", owners: telegram,
                kind: .userData, verdict: .blocked,
                regenerates: "Your Telegram accounts, sign-in keys and local storage. Clean individual caches, downloaded media or databases instead.",
                guidance: "Telegram › Settings › Data and Storage › Storage Usage › Clear cache."
            ),

            // MARK: WhatsApp
            KnowledgeEntry(
                id: "whatsapp.media", name: "WhatsApp media",
                pathPattern: "Library/Group Containers/group.net.whatsapp.WhatsApp.shared/Message/Media", owners: whatsapp,
                kind: .userData, verdict: .caution,
                regenerates: "Photos, videos and voice messages from your chats. If they aren't on your phone or in a backup, this may be the only copy.",
                guidance: "Delete media from inside WhatsApp so chats don't show missing files."
            ),
            KnowledgeEntry(
                id: "whatsapp.data", name: "WhatsApp's chats",
                pathPattern: "Library/Group Containers/group.net.whatsapp.WhatsApp.shared", owners: whatsapp,
                kind: .userData, verdict: .blocked,
                regenerates: "Your chats and WhatsApp's sign-in on this Mac."
            ),

            // MARK: Zoom
            KnowledgeEntry(
                id: "zoom.recordings", name: "Zoom recordings", pathPattern: "Documents/Zoom", owners: ["us.zoom.xos"],
                kind: .userData, verdict: .caution,
                regenerates: "Meetings you recorded to this Mac. They exist nowhere else."
            ),
        ]
}

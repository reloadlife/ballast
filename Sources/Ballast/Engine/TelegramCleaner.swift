import Foundation

/// Discovers cleanable Telegram macOS storage across App Store, direct and
/// beta variants: container temp files, caches, per-account downloaded media
/// and per-account Postbox local databases.
enum TelegramCleaner {
    static let bundleIDs = ["ru.keepcoder.Telegram", "org.telegram.desktop"]
    static let groupContainer = "Library/Group Containers/6N38VWS5BX.ru.keepcoder.Telegram"
    static let containerTmp = "Library/Containers/ru.keepcoder.Telegram/Data/tmp"

    /// Minimum size for individual Telegram entries to be offered.
    static let minimumBytes: Int64 = 10 << 20

    static func results(_ db: IndexDB, home: String = NSHomeDirectory(), minimumBytes: Int64 = minimumBytes) -> [ScanResult] {
        func lookup(_ display: String) -> DirRow? {
            let indexed = Paths.onVolume(display)
            guard let found = (try? db.locate(indexed))?.last, found.path == indexed, found.row.err == 0 else { return nil }
            return found.row
        }
        func children(_ display: String) -> [DirRow] {
            guard let row = lookup(display) else { return [] }
            return (try? db.children(of: row.id)) ?? []
        }

        var found: [ScanResult] = []

        // Container temp folder (often multiple GB of preview/export leftovers).
        let tmpPath = home + "/" + containerTmp
        if let row = lookup(tmpPath), row.total >= minimumBytes {
            found.append(ScanResult(
                target: Target(name: "Telegram temporary files", path: tmpPath, category: .caches, action: .contents),
                bytes: row.total, newest: row.newest
            ))
        }

        // Group container variants: appstore, beta, stable, etc.
        let groupPath = home + "/" + groupContainer
        let variants = children(groupPath).filter { !$0.name.hasPrefix(".") && $0.err == 0 }
        let multiVariant = variants.filter { variant in
            children(groupPath + "/" + variant.name).contains { $0.name.hasPrefix("account-") }
        }.count > 1

        for variant in variants {
            let variantPath = groupPath + "/" + variant.name
            let variantSuffix = multiVariant ? " (\(variant.name))" : ""

            let variantCaches: [(folder: String, label: String, action: CleanAction)] = [
                ("lottie-animations", "Telegram sticker animation cache", .remove),
                ("logs", "Telegram logs", .remove),
                ("temp", "Telegram shared temp files", .contents),
                ("Wallpapers", "Telegram cached wallpapers", .remove),
            ]
            for cache in variantCaches {
                let path = variantPath + "/" + cache.folder
                if let row = lookup(path), row.total >= minimumBytes {
                    found.append(ScanResult(
                        target: Target(name: cache.label + variantSuffix, path: path, category: .caches, action: cache.action),
                        bytes: row.total, newest: row.newest
                    ))
                }
            }

            let accounts = children(variantPath).filter { $0.name.hasPrefix("account-") && $0.err == 0 }
                .sorted { $0.total > $1.total }
            for (index, account) in accounts.enumerated() {
                let accountPath = variantPath + "/" + account.name
                let tag: String
                if multiVariant && accounts.count > 1 {
                    tag = " (\(variant.name) · account \(index + 1))"
                } else if multiVariant {
                    tag = " (\(variant.name))"
                } else if accounts.count > 1 {
                    tag = " (account \(index + 1))"
                } else {
                    tag = ""
                }

                // Pure per-account caches.
                for (sub, label) in [("cached", "Telegram account cache"), ("loom-plugins/sound-cache", "Telegram sound cache")] {
                    let path = accountPath + "/" + sub
                    if let row = lookup(path), row.total >= minimumBytes {
                        found.append(ScanResult(
                            target: Target(name: label + tag, path: path, category: .caches, action: .remove),
                            bytes: row.total, newest: row.newest
                        ))
                    }
                }

                // Downloaded media (re-downloads from Telegram servers on demand).
                let mediaPath = accountPath + "/postbox/media"
                if let row = lookup(mediaPath), row.total >= minimumBytes {
                    found.append(ScanResult(
                        target: Target(name: "Telegram downloaded media" + tag, path: mediaPath, category: .appData, action: .contents),
                        bytes: row.total, newest: row.newest
                    ))
                }

                // Postbox local database (SQLCipher cache of cloud chats; re-syncs
                // from Telegram servers when removed while Telegram is quit).
                let dbPath = accountPath + "/postbox/db"
                if let row = lookup(dbPath), row.total >= minimumBytes {
                    found.append(ScanResult(
                        target: Target(name: "Telegram chat database" + tag, path: dbPath, category: .appData, action: .remove),
                        bytes: row.total, newest: row.newest
                    ))
                }
            }
        }

        return found
    }
}

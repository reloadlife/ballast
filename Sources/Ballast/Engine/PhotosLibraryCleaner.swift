import Foundation

/// Finds regenerable caches inside Photos libraries (search index, thumbnails,
/// compute and analysis caches) while keeping `originals` and `Photos.sqlite`
/// strictly protected.
enum PhotosLibraryCleaner {
    /// Minimum cache size before offering a Photos cache folder.
    static let minimumBytes: Int64 = 20 << 20

    private static let internalCaches: [(subpath: String, label: String)] = [
        ("database/search/Spotlight", "Photos search index cache"),
        ("resources/derivatives", "Photos thumbnails & preview cache"),
        ("resources/caches", "Photos compute cache"),
        ("private/com.apple.mediaanalysisd/caches", "Photos media analysis cache"),
        ("private/com.apple.photoanalysisd/caches", "Photos analysis cache"),
        ("scopes/cloudsharing/caches", "Photos shared albums cache"),
    ]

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
        let picturesPath = home + "/Pictures"
        let libraries = children(picturesPath).filter {
            $0.name.lowercased().hasSuffix(".photoslibrary") && $0.err == 0
        }
        let multiLibrary = libraries.count > 1

        for library in libraries {
            let libraryPath = picturesPath + "/" + library.name
            let suffix = multiLibrary ? " (\(library.name.replacingOccurrences(of: ".photoslibrary", with: "")))" : ""
            for cache in internalCaches {
                let path = libraryPath + "/" + cache.subpath
                if let row = lookup(path), row.total >= minimumBytes {
                    found.append(ScanResult(
                        target: Target(name: cache.label + suffix, path: path, category: .appData, action: .contents),
                        bytes: row.total, newest: row.newest
                    ))
                }
            }
        }

        // Photos' external container cache.
        let containerCache = home + "/Library/Containers/com.apple.Photos/Data/Library/Caches"
        if let row = lookup(containerCache), row.total >= minimumBytes {
            found.append(ScanResult(
                target: Target(name: "Photos container cache", path: containerCache, category: .caches, action: .contents),
                bytes: row.total, newest: row.newest
            ))
        }

        return found
    }
}

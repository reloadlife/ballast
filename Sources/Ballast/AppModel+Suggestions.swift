import Foundation

/// Helpers for the Cleanup page and the dock. Computed only: the model's
/// stored state stays in AppModel.swift.
extension AppModel {
    /// Whether cleaning something already on the list also cleans `path`
    /// (it's on the list itself, or inside a folder that is).
    func isPlannedOrCovered(_ path: String) -> Bool {
        isPlanned(path) || plan.contains { Catalog.covers($0.path, action: $0.action, path) }
    }

    /// Whether a cleanup, Put Back or auto-clean is moving files. Reads
    /// `isScanning` too: `isCleaning` alone isn't observed, and both
    /// change together when a run starts or ends.
    var isCleaningObserved: Bool {
        isScanning && isCleaning
    }

    /// Index-based suggestions are on their way: nothing listed yet and
    /// a scan or update is running.
    var isLoadingSuggestions: Bool {
        cleanup.isEmpty && isScanning
    }

    /// The Cleanup page with everything ready ticked.
    func reviewEverythingReady() {
        dismissCleanReport()
        for result in safeSuggestions where !isPlannedOrCovered(result.target.path) { toggle(result) }
        requestedPane = .cleanup
    }

    /// The Cleanup page, narrowed to one kind of thing.
    func openCleanup(_ section: CleanupSection? = nil) {
        requestedCleanupSection = section
        requestedPane = .cleanup
    }
}

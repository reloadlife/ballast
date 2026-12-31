import SwiftUI

/// Helpers for the Clean Up page and the dock. Computed only: the model's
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

    /// A row's checkbox: on the list, and looked at where that's needed.
    /// Ticking a "check before cleaning" row is the look.
    func tick(_ result: ScanResult) -> Binding<Bool> {
        let path = result.target.path
        return Binding {
            if let planned = self.plan.first(where: { $0.path == path }) {
                return planned.safety.level != .caution || planned.included
            }
            return self.isPlannedOrCovered(path)
        } set: { on in
            if on {
                if !self.isPlannedOrCovered(path) { self.toggle(result) }
                if let item = self.plan.first(where: { $0.path == path }), item.safety.level == .caution {
                    self.setIncluded(item, true)
                }
            } else if let planned = self.plan.first(where: { $0.path == path }) {
                self.removeFromPlan(planned)
            }
        }
    }

    /// Quitting an app from a row is asking for that row to go: it's
    /// ticked, and turns ready once the app is closed.
    func quit(_ app: RunningApp, toClean results: [ScanResult]) {
        for result in results { tick(result).wrappedValue = true }
        quit(app)
    }

    /// The build folders of a project that can go without a second look.
    func sleepable(_ project: Project) -> [ScanResult] {
        project.folders.filter { listItem(for: $0)?.safety.level == .safe }
    }

    /// Moves every safe build folder of the projects to the Trash, on the
    /// Cleanup page, where the run and its Put Back show. Only those: what
    /// else is ticked stays ticked.
    func putToSleep(_ projects: [Project]) async {
        let folders = projects.flatMap(sleepable)
        guard !folders.isEmpty, !isBusyWithUserWork else { return }
        for folder in folders where !isPlannedOrCovered(folder.target.path) { toggle(folder) }
        requestedPane = .cleanup
        await cleanPlan(permanently: false, reviewedIDs: Set(folders.map(\.target.path)))
    }

    /// The Clean Up page with everything ready ticked.
    func reviewEverythingReady() {
        dismissCleanReport()
        for result in safeSuggestions where !isPlannedOrCovered(result.target.path) { toggle(result) }
        requestedPane = .cleanup
    }

    /// The Clean Up page, narrowed to one kind of thing.
    func openCleanup(_ section: CleanupSection? = nil) {
        requestedCleanupSection = section
        requestedPane = .cleanup
    }
}

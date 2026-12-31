import Foundation

/// What Home reads from the model: computed only.
extension AppModel {
    /// Everything worth doing now, most pressing first.
    var findings: [Finding] { Finding.all(findingInputs) }

    private var findingInputs: Finding.Inputs {
        let health = HealthModel.shared
        return Finding.Inputs(
            free: freeBytes, total: totalBytes, lowSpaceThreshold: preferences.lowSpaceThreshold,
            health: health.local, vulnerabilities: health.vulnerabilities?.matches.count ?? 0,
            load: SystemMonitor.shared.heavy,
            ready: safeReclaim, readyCount: safeSuggestions.count,
            quitFirst: quitFirstReclaim, appsToQuit: appsToQuit, stoppedTool: stoppedTool,
            trash: trashBytes,
            installers: (installers.count, installers.reduce(0) { $0 + $1.bytes }),
            unusedApps: (unusedApps.count, unusedApps.reduce(0) { $0 + $1.bytes }),
            growth: growth.report?.grew.first, growthSince: growth.report?.since,
            lostFullDiskAccess: lostFullDiskAccess, hasFullDiskAccess: hasFullDiskAccess,
            lockedByPrivacy: overview?.lockedByPrivacy ?? 0, lockedByPermissions: overview?.lockedByPermissions ?? 0)
    }
}

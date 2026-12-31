import AppKit
import SwiftUI

// MARK: Tools

/// What developer tools keep on this Mac: toolchains, simulators, models
/// and agents first, then Homebrew's packages and what brew can clean up. The saved
/// inventory shows at once; sizes, updates and descriptions arrive in the
/// background under a quiet progress line, and nothing on screen waits
/// for brew. Every long brew run can be cancelled.
struct ToolsView: View {
    let model: AppModel
    let explore: (String) -> Void
    @State private var tools = DeveloperToolsModel.shared
    @State private var query = ""
    @FocusState private var searchFocused: Bool
    @State private var updatesOnly = false
    @State private var sort: BrewPackage.Sort = .name
    @State private var pending: PackageChange?
    @State private var confirmingCleanup = false
    @State private var confirmingOrphans = false
    /// Filtered and sorted once per change, not on every render.
    @State private var visible: [BrewPackage] = []
    @State private var installedBytes: Int64 = 0
    @State private var figures = HomebrewExtrasFigures()

    private struct PackageChange: Identifiable {
        let package: BrewPackage
        let uninstall: Bool
        var id: String { package.id }
    }

    private var prefix: String? { Homebrew.executable.map(Homebrew.prefix(for:)) }

    var body: some View {
        let groups = ToolGroup.make(model.cleanup)
        ToolPage(maxWidth: groups.isEmpty ? Theme.Space.columnMax : Theme.Space.pageMax) {
            if groups.isEmpty {
                homebrew
            } else {
                PageColumns { toolchains(groups) } trailing: { homebrew }
            }
        }
        .searchable(text: $query, prompt: "Search Packages")
        .searchFocused($searchFocused)
        .onChange(of: AppModel.shared.searchRequested) {
            guard AppModel.shared.searchRequested else { return }
            AppModel.shared.searchRequested = false
            Task { searchFocused = true }
        }
        // The inventory reads only if it isn't on screen yet; the extras'
        // dry runs (several seconds of brew) run while the saved figures
        // show.
        .task { if !tools.brewLoaded { await tools.loadBrew() } }
        .task {
            // Brew's figures change only when packages do (and a package
            // change rereads them), so a recent check isn't repeated on
            // every visit. Refresh always asks again.
            let recent = tools.extrasCheckedAt.map { Date.now.timeIntervalSince($0) < 600 } ?? false
            if !recent { await tools.loadExtras() }
        }
        .onAppear {
            recompute()
            recountExtras()
        }
        .onChange(of: tools.packages) { recompute() }
        .onChange(of: query) { recompute() }
        .onChange(of: updatesOnly) { recompute() }
        .onChange(of: sort) { recompute() }
        .onChange(of: tools.orphans) { recountExtras() }
        .onChange(of: tools.oldVersions) { recountExtras() }
        .onChange(of: tools.fullCleanup) { recountExtras() }
        .confirmationDialog(pending.map { title(for: $0) } ?? "Package change",
                            isPresented: Binding(get: { pending != nil }, set: { if !$0 { pending = nil } }),
                            titleVisibility: .visible, presenting: pending) { change in
            Button(change.uninstall ? "Uninstall" : "Update", role: change.uninstall ? .destructive : nil) {
                tools.changePackage(change.package, uninstall: change.uninstall)
            }
        } message: { change in
            Text(message(for: change))
        }
        .confirmationDialog("Remove what Homebrew no longer needs?", isPresented: $confirmingCleanup, titleVisibility: .visible) {
            if let bytes = figures.cleanupBytes, bytes > 0 {
                Button("Remove Old Versions (\(bytes.bytes))") { Task { await tools.cleanupOldVersions(downloads: false) } }
            }
            if figures.downloadBytes > 0 {
                Button("Remove Old Versions and Downloads (\(figures.reclaimable.bytes))") {
                    Task { await tools.cleanupOldVersions(downloads: true) }
                }
            }
        } message: {
            Text("brew cleanup deletes them; they don't go to the Trash. Installed packages keep working, and brew downloads an installer again if it needs one.")
        }
        .confirmationDialog(orphanTitle, isPresented: $confirmingOrphans, titleVisibility: .visible) {
            Button("Uninstall", role: .destructive) { Task { await tools.removeOrphans() } }
        } message: {
            Text("\((tools.orphans ?? []).joined(separator: ", "))\n\nNothing installed needs them. brew autoremove uninstalls them; this doesn't use the Trash.")
        }
    }

    // MARK: Toolchains

    private func toolchains(_ groups: [ToolGroup]) -> some View {
        ChartSection(title: "Tools and models", note: "Tick what you don't need any more. It gathers in Clean Up, where nothing goes before you say so.",
                     padded: false) {
            VStack(spacing: 0) {
                ForEach(groups) { group in
                    if group.id != groups.first?.id { Hairline(leading: 34) }
                    CleanupFold(title: group.title, symbol: group.symbol,
                                summary: "\(group.rows.count) item\(group.rows.count == 1 ? "" : "s")",
                                bytes: .total(group.rows.map(\.reclaim)), onDisk: group.rows.reduce(0) { $0 + $1.bytes }) {
                        ForEach(group.rows) { result in
                            Hairline()
                            SuggestionRow(model: model, result: result, explore: explore)
                        }
                    }
                }
            }
            .padding(.horizontal, Theme.Space.inset)
        }
    }

    // MARK: Homebrew

    @ViewBuilder private var homebrew: some View {
        if Homebrew.executable == nil {
            EmptyChart(symbol: "shippingbox", title: "Homebrew isn't installed",
                       message: "Ballast looks for brew in /opt/homebrew and /usr/local. Install it from brew.sh, then open this screen again.") {
                Link("Open brew.sh", destination: URL(string: "https://brew.sh")!)
            }
        } else {
            HomebrewExtrasPanel(figures: figures, state: extrasActivity,
                                refresh: { Task { await tools.loadExtras(force: true) } },
                                cancel: { tools.cancelExtras() },
                                cleanUp: { confirmingCleanup = true },
                                removeOrphans: { confirmingOrphans = true })
            ToolOutcomeLine(message: tools.extras.message, failure: tools.extras.failure,
                            command: tools.extras.command, dismiss: { tools.dismissExtrasFeedback() })
            packages
        }
    }

    // MARK: Package list

    private var packages: some View {
        ChartSection(title: "Installed packages", note: summary, total: installedBytes, padded: false) {
            HStack(spacing: 10) {
                Picker("Show", selection: $updatesOnly) {
                    Text("All").tag(false)
                    Text(tools.updateCount > 0 ? "Updates (\(tools.updateCount))" : "Updates").tag(true)
                }
                .pickerStyle(.segmented)
                .tint(Theme.control)
                .labelsHidden()
                .fixedSize()
                .accessibilityLabel("Show")
                Picker("Sort", selection: $sort) {
                    ForEach(BrewPackage.Sort.allCases) { Text($0.rawValue).tag($0) }
                }
                .labelsHidden()
                .fixedSize()
                .accessibilityLabel("Sort")
                Button("Check Updates", systemImage: "icloud.and.arrow.down") { tools.checkForUpdates() }
                    .buttonStyle(.glass)
                    .help("Asks Homebrew online for new versions (brew update). Package changes run through brew; uninstalling doesn't use the Trash.")
                Button("Reload Installed", systemImage: "arrow.clockwise") {
                    Task { await tools.loadBrew(force: true) }
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.glass)
                .help("Reload installed packages from disk (offline)")
                .accessibilityLabel("Reload Installed Packages")
            }
            .controlSize(.small)
        } content: {
            VStack(alignment: .leading, spacing: 0) {
                if tools.brew.activity != nil || !tools.brew.isEmpty || tools.brew.command != nil {
                    VStack(alignment: .leading, spacing: 10) {
                        if let activity = tools.brew.activity {
                            ToolActivityLine(activity: activity, canCancel: tools.brew.canCancel, cancel: { tools.cancelBrew() })
                        }
                        ToolOutcomeLine(message: tools.brew.message, failure: tools.brew.failure,
                                        command: tools.brew.command, dismiss: { tools.dismissBrewFeedback() })
                    }
                    .padding(Theme.Space.inset)
                    ToolHairline()
                }
                list
            }
            .animation(Motion.animation(Motion.state), value: tools.brew)
        }
    }

    @ViewBuilder private var list: some View {
        if !tools.brewLoaded {
            SkeletonRows(count: 8)
                .padding(.horizontal, Theme.Space.inset)
        } else if visible.isEmpty {
            if !query.isEmpty {
                EmptyChart(symbol: "magnifyingglass", title: "No matching packages",
                           message: "Nothing installed matches \u{201C}\(query)\u{201D}\(updatesOnly ? " with an update waiting" : "").") {
                    Button("Show All Packages") {
                        query = ""
                        updatesOnly = false
                    }
                    .buttonStyle(.glass)
                }
            } else if updatesOnly {
                EmptyChart(symbol: "checkmark.circle", title: "Everything is up to date",
                           message: "Homebrew lists no newer versions. Check for Updates asks it for the latest list.") {
                    Button("Check for Updates") { tools.checkForUpdates() }
                        .buttonStyle(.glass)
                }
            } else {
                EmptyChart(symbol: "shippingbox", title: "No packages installed",
                           message: "Formulae and casks you install with brew show up here, with their sizes and updates.")
            }
        } else {
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(visible) { package in
                    if package.id != visible.first?.id { ToolHairline().padding(.leading, Theme.Space.inset + 32) }
                    PackageRow(package: package, change: tools.pendingChanges[package.id], prefix: prefix) { uninstall in
                        pending = PackageChange(package: package, uninstall: uninstall)
                    }
                }
            }
            .padding(.vertical, 4)
        }
    }

    private var summary: String {
        guard tools.brewLoaded else { return "Reading installed packages…" }
        var parts = ["\(tools.packages.count) installed",
                     tools.updateCount == 0 ? "no updates listed" : "\(tools.updateCount) update\(tools.updateCount == 1 ? "" : "s") available"]
        if tools.orphanCount > 0 { parts.append("\(tools.orphanCount) unneeded") }
        return parts.joined(separator: " · ") + ". App use is recorded where macOS has it; command-line use isn't."
    }

    private var extrasActivity: HomebrewExtrasActivity {
        HomebrewExtrasActivity(checkedAt: tools.extrasCheckedAt,
                               isLoadingOrphans: tools.isLoadingOrphans, isLoadingCleanup: tools.isLoadingCleanup,
                               isRemovingOrphans: tools.isRemovingOrphans, isCleaningUp: tools.isCleaningUp,
                               activity: tools.extras.activity, canCancel: tools.extras.canCancel)
    }

    private var orphanTitle: String {
        let count = tools.orphans?.count ?? 0
        return "Uninstall \(count) unneeded \(count == 1 ? "dependency" : "dependencies")?"
    }

    private func title(for change: PackageChange) -> String {
        change.uninstall ? "Uninstall \(change.package.name) \(change.package.installed)?"
            : "Update \(change.package.name) to \(change.package.available)?"
    }

    private func message(for change: PackageChange) -> String {
        if change.uninstall {
            let size = change.package.bytes.map { " and its \($0.bytes)" } ?? ""
            return "Homebrew removes \(change.package.name)\(size). It doesn't go to the Trash and can't be put back from Cleanup History. brew refuses if another package needs it."
        }
        return "Homebrew downloads and installs it with any dependencies it needs. This can take several minutes; you can keep using Ballast, and Cancel stops it."
    }

    private func recompute() {
        visible = BrewPackage.visible(tools.packages, query: query, updatesOnly: updatesOnly, sort: sort)
        installedBytes = tools.packages.reduce(0) { $0 + ($1.bytes ?? 0) }
    }

    private func recountExtras() {
        figures = HomebrewExtrasFigures(orphans: tools.orphans, oldVersions: tools.oldVersions,
                                        fullCleanup: tools.fullCleanup, prefix: prefix ?? "")
    }
}

/// Everything one developer tool keeps, whatever kind of cleanup it is.
struct ToolGroup: Identifiable {
    let id: String
    let title: String
    let symbol: String
    let rows: [ScanResult]

    /// Largest first; what belongs to no known tool comes together last.
    /// Homebrew has its own part of the screen.
    static func make(_ results: [ScanResult]) -> [ToolGroup] {
        let tools: Set<String> = ["xcode-sim", "android", "docker", "ai-models", "claude", "codex", "cursor", "t3code", "grok", "agentharness"]
        var groups: [String: (title: String, symbol: String, rows: [ScanResult])] = [:]
        for result in results where !result.target.path.hasPrefix("/opt/homebrew") {
            if let family = CleanerGroup.family(for: result), tools.contains(family.id) {
                groups[family.id, default: (family.title, family.symbol, [])].rows.append(result)
            } else if result.target.category == .developer {
                groups["other", default: ("Languages and other tools", "wrench.and.screwdriver", [])].rows.append(result)
            }
        }
        return groups.map { id, group in
            ToolGroup(id: id, title: group.title, symbol: group.symbol, rows: group.rows.sorted { $0.bytes > $1.bytes })
        }.sorted { a, b in
            if (a.id == "other") != (b.id == "other") { return b.id == "other" }
            let (x, y) = (Reclaim.total(a.rows.map(\.reclaim)).most, Reclaim.total(b.rows.map(\.reclaim)).most)
            return x == y ? a.id < b.id : x > y
        }
    }
}

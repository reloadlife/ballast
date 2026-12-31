import AppKit
import QuickLook
import SwiftUI

/// The names saved Shortcuts and `ballast://` links use. They never
/// change; `destination` says where each one is now.
enum Pane: String, CaseIterable, Identifiable, Hashable, Sendable {
    case overview = "Overview"
    case explorer = "Explorer"
    case cleanup = "Suggestions"
    case monitor = "System Monitor"
    case health = "Health"
    case homebrew = "Homebrew"
    case worktrees = "Git Worktrees"

    var id: Self { self }

    /// `ballast://overview`, `ballast://explorer`, `ballast://monitor` or `ballast://cleanup`,
    /// the links the widget and Shortcuts open.
    init?(link url: URL) {
        guard url.scheme == "ballast" else { return nil }
        switch url.host() {
        case "cleanup": self = .cleanup
        case "monitor": self = .monitor
        case "health": self = .health
        case "homebrew": self = .homebrew
        case "worktrees": self = .worktrees
        case "explorer": self = .explorer
        default: self = .overview
        }
    }

    var screen: Screen {
        switch self {
        case .overview: .home
        case .explorer: .disk
        case .cleanup: .cleanup
        case .monitor: .performance
        case .health: .health
        case .homebrew: .tools
        case .worktrees: .projects
        }
    }
}

/// Every page of the window. Each has its own row in the sidebar, so
/// nothing is more than one click away.
enum Screen: String, CaseIterable, Identifiable, Hashable, Sendable {
    case home = "Home"
    case cleanup = "Clean Up"
    case disk = "Disk"
    case files = "Big Files"
    case growth = "Growth"
    case performance = "Performance"
    case health = "Health"
    case phone = "iPhone"
    case projects = "Projects"
    case tools = "Tools"

    var id: Self { self }

    /// The sidebar's groups; the names only label them.
    static let groups: [(name: String?, screens: [Screen])] = [
        (nil, [.home]),
        ("Storage", [.cleanup, .disk, .files, .growth]),
        ("Mac and iPhone", [.performance, .health, .phone]),
        ("Developer", [.projects, .tools]),
    ]

    var symbol: String {
        switch self {
        case .home: "house"
        case .cleanup: "sparkles"
        case .disk: "square.grid.3x3.square"
        case .files: "doc"
        case .growth: "chart.line.uptrend.xyaxis"
        case .performance: "gauge.with.dots.needle.50percent"
        case .health: "heart.text.square"
        case .phone: "iphone"
        case .projects: "folder"
        case .tools: "shippingbox"
        }
    }

    /// Shows whichever disk is chosen; every other page is about the
    /// startup disk or the Mac.
    var followsDisk: Bool { self == .disk || self == .files || self == .growth }
    /// Works before the first scan.
    var needsIndex: Bool { self == .home || self == .cleanup || followsDisk }

    /// The names usage data already used before pages had their own rows.
    var telemetryID: ScreenID {
        switch self {
        case .home: .home
        case .disk, .files, .growth: .space
        case .projects, .tools: .projects
        case .performance: .activity
        case .cleanup: .cleanup
        case .health: .macChecks
        case .phone: .iPhone
        }
    }
}

/// The screen the detail column shows. Its identity drives the pane
/// transition, so each distinct screen surfaces with its own blur-crossfade.
private enum DetailScreen: Hashable {
    case welcome
    case screen(Screen, onOtherDisk: Bool)
}

struct RootView: View {
    @Bindable var model: AppModel
    @State private var current: Screen = .home
    @State private var forgetting: Disk?
    @State private var export: FolderExport?
    @State private var exportName = ""
    @State private var isExporting = false
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var shown: DetailScreen {
        let onOtherDisk = current.followsDisk && model.selectedDisk != .startup
        guard model.hasIndex || onOtherDisk || !current.needsIndex else { return .welcome }
        return .screen(current, onOtherDisk: onOtherDisk)
    }

    var body: some View {
        NavigationSplitView {
            Sidebar(model: model, current: current, show: show)
                .navigationSplitViewColumnWidth(min: 200, ideal: 220, max: 220)
        } detail: {
            // Keep a concrete detail host across destinations. A Group forwards
            // each destination's root (and toolbar preferences) directly to the
            // split view; switching to the developer lists can displace the
            // sidebar and header outside the window on macOS.
            ZStack(alignment: .topLeading) {
                detail(shown)
                    .id(shown)
                    .transition(.pane(reduceMotion: reduceMotion))
            }
            .animation(Motion.pane(reduceMotion: reduceMotion), value: shown)
            // The dock floats over the bottom of every screen; the inset
            // gives scrolling content a bottom margin so it never covers it,
            // and the margin eases in and out with the dock.
            .modifier(DockInset(model: model, isCovered: current == .cleanup, open: { show(.cleanup) }))
            // No screen sets a minimum width for the detail column: SwiftUI
            // adds it to the sidebar's in the split view's constraints. This
            // flexible frame also keeps the dock's own width out of them.
            .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
            .background(Theme.water)
            .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
            .navigationTitle(current.rawValue)
            .modifier(StatusSubtitle(model: model, screen: current))
            // Dropping onto any screen gathers the files; the dock shows them.
            .modifier(ListDropTarget(model: model))
        }
        .toolbar {
            if current.followsDisk, !model.sidebarDisks.isEmpty {
                ToolbarItem { DiskPicker(model: model) { forgetting = $0 } }
            }
            ToolbarItemGroup { ScanControls(model: model, screen: current, startExport: startExport) }
        }
        .sheet(isPresented: $model.isHistoryShown) {
            CleanupHistorySheet(model: model)
        }
        .quickLookPreview($model.quickLookURL)
        // The save panel's format menu picks CSV or JSON.
        .fileExporter(isPresented: $isExporting, document: export, contentTypes: FolderExport.readableContentTypes,
                      defaultFilename: exportName) { _ in export = nil }
        .modifier(ExportFocus(model: model, screen: current, startExport: startExport))
        .focusedSceneValue(\.findAction, FindAction {
            switch current {
            case .cleanup, .projects, .tools, .performance: break
            default: show(.disk)
            }
            model.searchRequested = true
        })
        .focusedSceneValue(\.goAction, GoAction(perform: show))
        .alert(model.refusal.map { "Can't add \($0.name)" } ?? "",
               isPresented: Binding(get: { model.refusal != nil }, set: { if !$0 { model.dismissRefusal() } }),
               presenting: model.refusal) { _ in
            Button("OK") {}
        } message: { refusal in
            Text(refusal.reason)
        }
        .confirmationDialog(forgetting.map { "Forget \($0.name)?" } ?? "",
                            isPresented: Binding(get: { forgetting != nil }, set: { if !$0 { forgetting = nil } }),
                            presenting: forgetting) { disk in
            Button("Forget \(disk.name)", role: .destructive) { Task { await model.forgetDisk(disk.uuid) } }
        } message: { _ in
            Text("Ballast deletes its index of this drive. Nothing on the drive is touched; scan it again to see it here.")
        }
        .modifier(DropRelay(model: model))
        .task {
            PhoneModel.shared.start()
            await model.start()
        }
        .onChange(of: current.telemetryID, initial: true) { _, screen in
            model.telemetry.recordOncePerRun(.screenOpened(screen))
        }
        .onAppear {
            MainWindow.openWindow = openWindow
            MainWindow.openSettingsAction = openSettings
            showRequestedPane()
        }
        .onChange(of: model.requestedPane) { showRequestedPane() }
        // Widget links land in this window rather than a new one; with no
        // window open, SwiftUI opens one and delivers the link to it.
        .handlesExternalEvents(preferring: ["*"], allowing: ["*"])
        .onOpenURL { url in
            guard let linked = Pane(link: url) else { return }
            show(linked.screen)
            // Not MainWindow.show(): at launch this window isn't visible
            // yet, and that would open a second one.
            NSApp.activate()
        }
    }

    @ViewBuilder
    private func detail(_ screen: DetailScreen) -> some View {
        switch screen {
        case .welcome: WelcomeView(model: model)
        case .screen(let screen, let onOtherDisk):
            switch screen {
            case .home: HomeView(model: model, go: show, explore: explore)
            case .cleanup: CleanupView(model: model, explore: explore) { show(.home) }
            // Nothing to map before its first scan, which this offers.
            case .disk where onOtherDisk && model.selectedDiskInfo?.isScanned != true:
                DriveFilesView(model: model, open: openFolder) { forgetting = $0 }
            case .disk: ExplorerView(model: model, explore: explore)
            case .files where onOtherDisk: DriveFilesView(model: model, open: openFolder) { forgetting = $0 }
            case .files: FilesView(model: model, open: openFolder)
            case .growth: GrewView(model: model, explore: explore)
            case .performance: SystemMonitorView(model: model)
            case .health: HealthView()
            case .phone: PhonePage(explore: explore)
            case .projects: ProjectsView(model: model, explore: explore)
            case .tools: ToolsView(model: model, explore: explore)
            }
        }
    }

    /// File › Export… for what the window shows: the open folder's
    /// children in Disk, the largest folders in Big Files. Built where it's used
    /// (the More menu, the focused scene value), so the window doesn't
    /// redraw as Disk opens folders.
    @MainActor
    fileprivate static func exportAction(model: AppModel, screen: Screen?,
                                         start: @escaping ([ExportRow], String) -> Void) -> ExportAction? {
        guard model.activeOverview != nil else { return nil }
        switch screen {
        case .disk:
            guard let folder = model.trail.last, !model.children.isEmpty else { return nil }
            let name = model.trail.count == 1 ? model.activeDiskName : folder.name
            return ExportAction(id: "map:\(model.activeDiskName):\(folder.id)", title: "Export Folder List…") {
                start(model.explorerExport, "\(name) folders")
            }
        case .files:
            guard !model.activeHotspots.isEmpty else { return nil }
            return ExportAction(id: "files:\(model.activeDiskName)", title: "Export Largest Folders…") {
                start(model.hotspotExport, "Largest folders")
            }
        default:
            return nil
        }
    }

    private func startExport(_ rows: [ExportRow], _ name: String) {
        model.noteFeature(.export)
        export = FolderExport(rows: rows)
        exportName = name
        isExporting = true
    }

    /// E.g. Review Cleanup… in the menu bar item.
    private func showRequestedPane() {
        guard let requested = model.requestedPane else { return }
        show(requested.screen)
        model.requestedPane = nil
    }

    private func show(_ screen: Screen) {
        current = screen
        if !screen.followsDisk { Task { await model.selectDisk(.startup) } }
    }

    private func openFolder(_ id: Int64) {
        model.open(id)
        show(.disk)
    }

    private func explore(_ path: String) {
        Task { await model.open(path: path) }
        show(.disk)
    }
}

// MARK: Toolbar subtitle

/// Status, and which disk is showing once there's more than one to
/// choose from. A modifier, so the status changing twice a second during a
/// scan redraws only this, not the window's screens.
private struct StatusSubtitle: ViewModifier {
    let model: AppModel
    let screen: Screen

    func body(content: Content) -> some View {
        content.navigationSubtitle(subtitle)
    }

    private var subtitle: String {
        switch screen {
        case .cleanup: return "Tick what can go"
        case .health: return "Drive, security and package vulnerabilities"
        case .performance, .projects, .tools: return ""
        case .phone: return PhoneModel.shared.status.name ?? "Not connected"
        case .home: return model.statusLine(for: .startup)
        case .disk, .files, .growth: break
        }
        let status = model.statusLine(for: model.selectedDisk)
        guard !model.sidebarDisks.isEmpty, !model.isScanning else { return status }
        return status.isEmpty ? model.activeDiskName : "\(model.activeDiskName) · \(status)"
    }
}

/// The export action as a focused scene value, read here rather than in
/// RootView's body for the same reason as StatusSubtitle.
private struct ExportFocus: ViewModifier {
    let model: AppModel
    let screen: Screen?
    let startExport: ([ExportRow], String) -> Void

    func body(content: Content) -> some View {
        content.focusedSceneValue(\.exportAction, RootView.exportAction(model: model, screen: screen, start: startExport))
    }
}

// MARK: Drop ballast

/// Fires the drop moment's stage from each cleanup report: items moved to
/// the Trash drain into the Trash band (stage 1); space actually freed, by
/// Empty Trash or a permanent clean, drains into open water (stage 2). A
/// report that moved nothing still tells screens holding their figures to
/// let go. Which band the bytes leave is noted when the cleanup starts,
/// while the suggestions still list what it cleans.
private struct DropRelay: ViewModifier {
    let model: AppModel
    @Environment(\.ballastDrop) private var drop
    /// The gathered items' bands, from the start of the running cleanup.
    @State private var known: [String: DepthBar.Category] = [:]

    private struct Key: Equatable {
        let freed: Int64
        let trashed: Int64
        let outcomes: Int
        let record: UUID?
    }

    private var key: Key? {
        model.lastClean.map { Key(freed: $0.freed, trashed: $0.movedToTrash, outcomes: $0.outcomes.count, record: $0.record?.id) }
    }

    func body(content: Content) -> some View {
        content
            .onChange(of: model.isDroppingBallast) { _, dropping in
                if dropping { known = model.depthCategories(of: model.readyItems) }
            }
            .onChange(of: key) { _, new in
                guard new != nil, let report = model.lastClean else { return }
                drop.play(model.dropStage(for: report, known: known))
                known = [:]
            }
    }
}

// MARK: Dock

/// The dock's bottom inset on the detail column. The inset's height
/// changing moves every screen's content by the dock's height, so the
/// change animates with the dock (layout in, exit out) instead of jumping.
/// A modifier, so the plan changing redraws only this, not RootView.
private struct DockInset: ViewModifier {
    let model: AppModel
    /// The Clean Up page is open, which shows the same and more.
    let isCovered: Bool
    let open: () -> Void

    private var isShown: Bool { !isCovered && (!model.plan.isEmpty || model.measuring > 0) }

    func body(content: Content) -> some View {
        content
            .safeAreaInset(edge: .bottom, spacing: 0) { DockHost(model: model, isShown: isShown, open: open) }
            .animation(Motion.animation(isShown ? Motion.layout : Motion.exit), value: isShown)
    }
}

/// Files and folders dropped from Finder onto any screen are gathered to
/// clean. While something is dragged over, a sea hairline marks the target.
private struct ListDropTarget: ViewModifier {
    let model: AppModel
    @State private var isTargeted = false
    @Environment(\.displayScale) private var displayScale

    func body(content: Content) -> some View {
        content
            .dropDestination(for: URL.self) { urls, _ in
                let files = urls.filter(\.isFileURL)
                guard !files.isEmpty else { return false }
                Task { await model.add(urls: files) }
                return true
            } isTargeted: { targeted in
                Motion.with(targeted ? Motion.feedback : Motion.exit) { isTargeted = targeted }
            }
            .overlay {
                if isTargeted {
                    RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous)
                        .strokeBorder(Theme.sea, lineWidth: 2)
                        .background(Theme.sea.opacity(0.05),
                                    in: RoundedRectangle(cornerRadius: Theme.Radius.card, style: .continuous))
                        .padding(8)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                        .transition(.opacity)
                }
            }
    }
}

/// Places the Ballast dock while something is gathered to clean.
private struct DockHost: View {
    let model: AppModel
    let isShown: Bool
    let open: () -> Void

    var body: some View {
        ZStack {
            if isShown {
                BallastDock(count: model.plan.count, bytes: model.planReclaim.most,
                            needsYou: model.plan.count(where: { !$0.isReady }), measuring: model.measuring, review: open)
                .padding(.horizontal, Theme.Space.inset)
                .padding(.top, 8)
                .padding(.bottom, 14)
                .transition(.asymmetric(insertion: .opacity.combined(with: .scale(scale: 0.92, anchor: .bottom)),
                                        removal: .opacity.combined(with: .scale(scale: 0.96, anchor: .bottom))))
            }
        }
        .frame(maxWidth: .infinity)
        // Exits faster than entrances.
        .animation(Motion.animation(isShown ? Motion.layout : Motion.exit), value: isShown)
    }
}

// MARK: Sidebar

/// The pages, in groups. Not a List: its selection and icons only come in
/// the system's accent color. Arrow keys move once it has focus, and the Go
/// menu has every page.
private struct Sidebar: View {
    let model: AppModel
    let current: Screen
    let show: (Screen) -> Void

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(Screen.groups, id: \.screens) { group in
                    if let name = group.name {
                        Text(name)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 10)
                            .padding(.top, 16)
                            .padding(.bottom, 2)
                            .accessibilityAddTraits(.isHeader)
                    }
                    ForEach(group.screens) { screen in
                        SidebarRow(model: model, screen: screen, isSelected: screen == current) { show(screen) }
                    }
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
        }
        .focusable()
        .focusEffectDisabled()
        .onMoveCommand { direction in
            let all = Screen.allCases
            guard let index = all.firstIndex(of: current) else { return }
            switch direction {
            case .up where index > 0: show(all[index - 1])
            case .down where index < all.count - 1: show(all[index + 1])
            default: break
            }
        }
        .safeAreaInset(edge: .bottom) { SidebarFooter(model: model) }
        .background { Theme.sidebar.ignoresSafeArea() }
    }
}

/// One page. Its badge is what's gathered to clean, or the Homebrew updates
/// Ballast already knows of (without asking the network).
private struct SidebarRow: View {
    let model: AppModel
    let screen: Screen
    let isSelected: Bool
    let show: () -> Void
    @State private var isHovered = false
    private var tools: DeveloperToolsModel { .shared }

    private var count: Int {
        switch screen {
        case .cleanup: model.plan.count
        case .tools: tools.brewLoaded ? tools.updateCount : 0
        default: 0
        }
    }

    var body: some View {
        Button(action: show) {
            HStack(spacing: 10) {
                Image(systemName: screen.symbol).frame(width: 20)
                Text(screen.rawValue)
                Spacer(minLength: 4)
                if screen == .phone, let name = PhoneModel.shared.status.name {
                    Circle().fill(isSelected ? Theme.onInk : Theme.sea).frame(width: 7, height: 7).accessibilityLabel("\(name) is connected")
                }
                if count > 0 {
                    Text(count, format: .number)
                        .font(.callout.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(screen == .cleanup ? AnyShapeStyle(Theme.onAccent) : AnyShapeStyle(.primary))
                        .padding(.horizontal, 6)
                        .background(screen == .cleanup ? Theme.accent : Theme.contour, in: .rect(cornerRadius: 4))
                }
            }
            .fontWeight(.medium)
            .lineLimit(1)
            .foregroundStyle(isSelected ? AnyShapeStyle(Theme.onInk) : AnyShapeStyle(.primary))
            .padding(.horizontal, 10)
            .frame(height: 34)
            .background(isSelected ? Theme.ink : isHovered ? Theme.contour : .clear, in: .rect(cornerRadius: Theme.Radius.row))
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { isHovered = $0 }
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

/// Which disk the storage pages show, once there's more than one.
private struct DiskPicker: View {
    let model: AppModel
    let forget: (Disk) -> Void

    var body: some View {
        Menu {
            Picker("Disk", selection: Binding(get: { model.selectedDisk }, set: { disk in Task { await model.selectDisk(disk) } })) {
                Text("\(Paths.volumeName) (\(model.freeBytes.bytes) available)").tag(DiskID.startup)
                ForEach(model.sidebarDisks) { disk in
                    Text("\(disk.name) (\(detail(disk)))").tag(DiskID.volume(disk.uuid))
                }
            }
            .pickerStyle(.inline)
            if let disk = model.selectedDiskInfo, disk.isScanned {
                Divider()
                Button("Forget \(disk.name)…", role: .destructive) { forget(disk) }.disabled(model.isBusyWithUserWork)
            }
        } label: {
            Label(model.activeDiskName, systemImage: model.selectedDiskInfo?.isRemovable == true ? "externaldrive" : "internaldrive")
                .labelStyle(.titleAndIcon)
        }
        .help("Choose which disk to look at")
    }

    private func detail(_ disk: Disk) -> String {
        !disk.isConnected ? "not connected" : disk.isScanned ? "\((disk.mounted?.free ?? 0).bytes) available" : "not scanned yet"
    }
}

// MARK: Scan controls

private struct ScanControls: View {
    let model: AppModel
    let screen: Screen?
    let startExport: ([ExportRow], String) -> Void

    /// Update acts on the disk on screen: a drive with a change log
    /// (APFS, Mac OS Extended) is updated, any other drive rescanned.
    private var updateHelp: String {
        guard let disk = model.selectedDiskInfo else { return "Rescan only folders that changed since last time" }
        if !disk.isConnected { return "\(disk.name) isn't connected" }
        return disk.isJournaled && disk.isScanned ? "Rescan only folders on \(disk.name) that changed since last time"
            : "Scan \(disk.name) again"
    }

    private var canUpdate: Bool {
        guard let disk = model.selectedDiskInfo else { return model.hasIndex }
        return disk.isConnected && disk.isScanned
    }

    var body: some View {
        // Only work the user started holds these back: a background update
        // leaves Update enabled, and pressing it takes over from that update.
        if model.isBusyWithUserWork {
            Button("Stop", systemImage: "stop.fill") { model.cancelScan() }
                .help("Stop; the saved index stays as it was")
        } else {
            Button("Update", systemImage: "arrow.clockwise") { Task { await model.updateSelectedDisk() } }
                .help(updateHelp)
                .keyboardShortcut("r")
                .disabled(!canUpdate)
            Menu {
                Button("Full Rescan", systemImage: "internaldrive") { Task { await model.rescanSelectedDisk() } }
                    .disabled(model.selectedDiskInfo.map { !$0.isConnected } ?? false)
                Button("Scan Locked Folders as Admin…", systemImage: "lock.open") {
                    Task { await model.rescanLockedAsAdmin() }
                }
                .disabled(model.selectedDisk != .startup || (model.overview?.lockedByPermissions ?? 0) == 0)
                Divider()
                ExportMenuItem(model: model, screen: screen, startExport: startExport)
                Button("Cleanup History…", systemImage: "clock.arrow.circlepath") { model.isHistoryShown = true }
                Button("Full Disk Access Settings…", systemImage: "hand.raised") { Access.openFullDiskAccessSettings() }
            } label: {
                Label("More", systemImage: "ellipsis.circle")
            }
        }
    }
}

/// The More menu's Export item, a leaf so Disk opening folders redraws
/// only it, not the toolbar's scan controls.
private struct ExportMenuItem: View {
    let model: AppModel
    let screen: Screen?
    let startExport: ([ExportRow], String) -> Void

    var body: some View {
        if let export = RootView.exportAction(model: model, screen: screen, start: startExport) {
            Button(export.title, systemImage: "square.and.arrow.up", action: export.perform)
        }
    }
}

// MARK: Sidebar footer

private struct SidebarFooter: View {
    let model: AppModel

    private var disconnectedDisk: Disk? {
        guard let disk = model.selectedDiskInfo, !disk.isConnected else { return nil }
        return disk
    }

    private var shownFree: Int64? {
        if let disk = model.selectedDiskInfo { return disk.mounted?.free }
        return model.freeBytes
    }

    private var shownTotal: Int64 {
        model.selectedDiskInfo?.mounted?.total ?? model.selectedDiskInfo?.total ?? model.totalBytes
    }

    private var shownUsed: Int64 {
        guard let shownFree else { return 0 }
        return max(shownTotal - shownFree, 0)
    }

    private var isLow: Bool {
        if model.selectedDiskInfo == nil { return model.isLowOnSpace }
        guard let shownFree, shownTotal > 0 else { return false }
        return shownFree * 10 < shownTotal
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            if let status = model.status {
                VStack(alignment: .leading, spacing: 5) {
                    DepthProgress(fraction: model.progress)
                    Text(status.title).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                }
                .transition(.opacity)
            } else if let error = model.errorMessage {
                // Information, not a hazard to act on: no magenta.
                VStack(alignment: .leading, spacing: 5) {
                    Label(error, systemImage: "exclamationmark.circle")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(3)
                        .help(error)
                    if !model.isBusyWithUserWork {
                        Button("Retry Update") { Task { await model.updateSelectedDisk() } }
                            .buttonStyle(.textLink)
                            .font(.caption)
                    }
                }
            }
            Divider().padding(.vertical, 1)
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                Text(model.activeDiskName)
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 4)
                Text(shownTotal.compactBytes)
                    .font(.caption)
                    .foregroundStyle(.tertiary)
                    .monospacedDigit()
            }
            if disconnectedDisk != nil {
                Text("Not connected")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            } else if let shownFree {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Sounding(bytes: shownFree, font: Theme.sounding.weight(.semibold),
                             style: AnyShapeStyle(isLow ? Theme.hazard : Color.primary))
                    Text("available").font(.callout).foregroundStyle(.secondary)
                }
                .lineLimit(1)
                SizeBar(fraction: shownTotal > 0 ? Double(shownUsed) / Double(shownTotal) : 0,
                        tint: isLow ? Theme.hazard : Theme.sea)
                    .frame(height: 5)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .accessibilityElement(children: .combine)
        .animation(Motion.animation(model.status == nil ? Motion.exit : Motion.state), value: model.status == nil)
    }
}

// MARK: Welcome

/// First run: one clear step, on open water. While a saved index opens at
/// launch, Home's shape in skeleton instead, so the pitch and its
/// Scan button don't flash up for someone who has scanned before.
private struct WelcomeView: View {
    let model: AppModel

    var body: some View {
        if model.hadIndexAtLaunch && model.status == nil {
            OpeningHome { welcome }
        } else {
            welcome
        }
    }

    private var welcome: some View {
        VStack(spacing: 20) {
            // All that's known before a scan: how much of the disk is used.
            DiskBlock(segments: [.init(category: .yourFiles, name: "Used", bytes: model.usedBytes)], free: model.freeBytes, risen: false)
                .frame(maxWidth: 420, maxHeight: 300)
            VStack(spacing: 8) {
                Text(model.isScanning ? "Measuring your disk…" : "See what's taking up space")
                    .font(.largeTitle.weight(.semibold))
                    .multilineTextAlignment(.center)
                Text("Ballast measures every folder once, about two minutes. After that it only rechecks what changed, so it opens instantly.")
                    .multilineTextAlignment(.center)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: 440)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let status = model.status {
                ScanProgressView(status: status, fraction: model.progress, showsBar: true)
                    .frame(maxWidth: 380)
            } else {
                Button("Scan Disk") { Task { await model.fullScan() } }
                    .buttonStyle(.inkLarge)
                    .keyboardShortcut(.defaultAction)
                    .disabled(model.isBusyWithUserWork)
                if let error = model.errorMessage {
                    Label(error, systemImage: "exclamationmark.circle")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: 440)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            if !model.hasFullDiskAccess && !model.isScanning {
                HStack(spacing: 6) {
                    Text("For a complete picture, allow Full Disk Access first.")
                        .foregroundStyle(.secondary)
                    Button("Open Settings") { Access.openFullDiskAccessSettings() }
                        .buttonStyle(.textLink)
                }
                .font(.callout)
            }
        }
        .padding(40)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

import AppKit
import SwiftUI

enum SettingsTab: String, CaseIterable, Identifiable {
    case general, scanning, safety, autoClean, notifications, permissions, data, privacy, about

    var id: Self { self }

    /// Remembers the open tab; other screens set it before `openSettings()`
    /// to land on the right one.
    static let key = "settingsTab"

    static func select(_ tab: SettingsTab) {
        UserDefaults.standard.set(tab.rawValue, forKey: key)
    }

    var title: String {
        switch self {
        case .general: "General"
        case .scanning: "Scanning"
        case .safety: "Safety"
        case .autoClean: "Auto-Clean"
        case .notifications: "Notifications"
        case .permissions: "Permissions"
        case .data: "Data"
        case .privacy: "Privacy"
        case .about: "About"
        }
    }

    var symbol: String {
        switch self {
        case .general: "gearshape"
        case .scanning: "internaldrive"
        case .safety: "checkmark.shield"
        case .autoClean: "clock.arrow.circlepath"
        case .notifications: "bell.badge"
        case .permissions: "hand.raised"
        case .data: "cylinder.split.1x2"
        case .privacy: "lock.shield"
        case .about: "info.circle"
        }
    }

    static let appTabs: [SettingsTab] = [.general, .scanning, .safety, .autoClean, .notifications]
    static let systemTabs: [SettingsTab] = [.permissions, .data, .privacy, .about]
}

/// Native sidebar-navigated macOS Settings window supporting all nine
/// preference categories cleanly without toolbar crowding or clipped forms.
struct SettingsView: View {
    let model: AppModel
    @AppStorage(SettingsTab.key) private var tab = SettingsTab.general

    var body: some View {
        NavigationSplitView {
            List(selection: Binding<SettingsTab?>(
                get: { tab },
                set: { if let next = $0 { tab = next } }
            )) {
                Section("Ballast") {
                    ForEach(SettingsTab.appTabs) { item in
                        Label(item.title, systemImage: item.symbol).tag(item)
                    }
                }
                Section("System") {
                    ForEach(SettingsTab.systemTabs) { item in
                        Label(item.title, systemImage: item.symbol).tag(item)
                    }
                }
            }
            .listStyle(.sidebar)
            .navigationSplitViewColumnWidth(min: 180, ideal: 196, max: 220)
        } detail: {
            detailView(for: tab)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .navigationTitle(tab.title)
        }
        .frame(minWidth: 740, minHeight: 520)
        // Settings can open before the main window has loaded anything.
        .task { await model.start() }
    }

    @ViewBuilder
    private func detailView(for tab: SettingsTab) -> some View {
        switch tab {
        case .general: GeneralSettingsView(model: model)
        case .scanning: ScanningSettingsView(model: model)
        case .safety: SafetySettingsView(model: model)
        case .autoClean: AutoCleanSettingsView(model: model)
        case .notifications: NotificationsSettingsView(model: model)
        case .permissions: PermissionsSettingsView(model: model)
        case .data: DataSettingsView(model: model)
        case .privacy: PrivacySettingsView(model: model)
        case .about: AboutSettingsView()
        }
    }
}

extension View {
    /// A settings pane: scrollable grouped form that adapts gracefully to
    /// longer descriptions, lists, and larger accessibility text.
    func settingsPane(scrolls: Bool = false) -> some View {
        formStyle(.grouped)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// Folders the user picked, with Add and Remove. Stored as display paths.
struct FolderList: View {
    @Binding var folders: [String]
    let empty: String
    /// Open panel button title, e.g. "Exclude".
    let prompt: String

    var body: some View {
        if folders.isEmpty {
            Text(empty).foregroundStyle(.secondary)
        }
        ForEach(folders, id: \.self) { path in
            HStack(spacing: 10) {
                Image(nsImage: Icons.icon(for: path))
                    .resizable()
                    .frame(width: 20, height: 20)
                VStack(alignment: .leading, spacing: 1) {
                    Text((path as NSString).lastPathComponent)
                    Text(path.replacingOccurrences(of: Catalog.home, with: "~"))
                        .font(.subheadline)
                        .foregroundStyle(Theme.pathText)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                Spacer()
                Button("Remove", systemImage: "minus.circle") {
                    Motion.with(Motion.exit) { folders.removeAll { $0 == path } }
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
                .help("Remove \((path as NSString).lastPathComponent) from this list")
            }
            .contextMenu {
                Button("Show in Finder") { Finder.reveal(path) }
            }
            .transition(.opacity.combined(with: .scale(scale: 0.98)))
        }
        HStack {
            Spacer()
            Button("Add Folder…") { choose() }
        }
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        panel.directoryURL = URL(fileURLWithPath: NSHomeDirectory())
        panel.prompt = prompt
        guard panel.runModal() == .OK else { return }
        // One assignment, so the change is saved (and acted on) once.
        var updated = folders
        for url in panel.urls {
            let path = Preferences.normalized(url.path)
            if path != "/", !updated.contains(path) { updated.append(path) }
        }
        folders = updated.sorted { $0.localizedStandardCompare($1) == .orderedAscending }
    }
}

import AppKit
import SwiftUI

// Rows of the Cleanup page and Files, as views that take plain values (and closures for
// what they do), so they render in previews and snapshot tests. Every
// row ends on the byte column; every row that shows a location has
// "What is this?" with the row's own verdict.

/// Whether a row in Files is gathered; nil for what can't be cleaned.
private func added(_ item: PlanItem, _ planned: Bool) -> Bool? {
    item.safety.level == .blocked ? nil : planned
}

// MARK: One thing to clean

/// The checkbox of a row, or of a fold over all its rows (mixed when only
/// some are ticked).
struct TickBox: View {
    let name: String
    let sources: [Binding<Bool>]
    var help = ""

    var body: some View {
        Toggle(sources: sources, isOn: \.self) { Text("Clean \(name)") }
            .toggleStyle(.checkbox)
            .labelsHidden()
            .frame(width: 22)
            .help(help)
    }
}

/// Stands where the checkbox would, for what can only be looked at.
struct LookOnlyMark: View {
    var help = "Look at this one yourself"

    var body: some View {
        Image(systemName: "eye")
            .foregroundStyle(.secondary)
            .frame(width: 22)
            .help(help)
            .accessibilityLabel(help)
    }
}

/// A verdict's shape and what it means here.
struct VerdictLine: View {
    let level: Safety.Level
    let text: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 5) {
            SafetyMark(level: level)
            Text(text)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .font(.subheadline)
    }
}

/// What a row can do; each is optional so previews pass nothing.
struct CleanupRowActions {
    var quit: ((RunningApp) -> Void)?
    var explore: () -> Void = {}
    /// Takes a hand-picked row off the page.
    var remove: (() -> Void)?
}

/// Anything with its own checkbox: a cache, a build folder, a tool's own
/// cleanup, or something picked by hand.
struct CleanupRow: View {
    let name: String
    let path: String
    let bytes: Int64
    let reclaim: Reclaim
    /// Its verdict and action; nil when Ballast has no way to clean it.
    let item: PlanItem?
    /// Nil shows it as something to look at.
    var tick: Binding<Bool>?
    /// Ticked because something bigger on the page cleans it too.
    var covered = false
    /// What the knowledge base says about it, when it knows the place.
    var explanation: KnowledgeExplanation?
    /// Unix seconds of its last change, where age helps decide.
    var newest: Int64?
    /// To run by hand, for what Ballast only shows.
    var command: String?
    var actions = CleanupRowActions()
    @State private var copied = false

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            if let tick {
                TickBox(name: name, sources: [tick], help: covered ? "Something bigger that's ticked cleans this too" : "")
                    .disabled(covered)
            } else {
                LookOnlyMark()
            }

            VStack(alignment: .leading, spacing: 2) {
                Text(name)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(detail)
                    .font(.subheadline)
                    .foregroundStyle(Theme.pathText)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(path)
                if let item { VerdictLine(level: item.safety.level, text: verdict(item)) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            if let app = item?.safety.app, let quit = actions.quit {
                Button("Quit \(app.name)") { quit(app) }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .help("Asks \(app.name) to quit; it can still ask you to save documents")
            }
            if tick == nil, let command {
                Button(copied ? "Copied" : "Copy Command", systemImage: copied ? "checkmark" : "terminal") { copy(command) }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .help("Copy terminal command: \(command)")
            }
            // Only where looking first matters; the menu has it for the rest.
            if item?.safety.level != .safe, item?.safety.level != .quitFirst {
                Button("Explore", action: actions.explore)
                    .buttonStyle(.borderless)
                    .font(.subheadline)
                    .foregroundStyle(Theme.sea)
                    .help("Show \(name) in the map of your disk")
            }
            if let newest {
                AgeLabel(newest: newest)
                    .frame(width: 76, alignment: .trailing)
            }
            WhatIsThisButton(path: path, level: item?.safety.level)
            if item != nil {
                ReclaimColumn(reclaim: reclaim, onDisk: bytes)
            } else {
                ByteColumn(bytes: bytes, dimmed: true)
            }
            if let remove = actions.remove {
                Button("Take \(name) off this page", systemImage: "xmark", action: remove)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .foregroundStyle(.secondary)
                    .help("Take it off this page")
            }
        }
        .padding(.vertical, Theme.Space.rowY)
        .contentShape(Rectangle())
        .rowHover()
        .draggable(URL(fileURLWithPath: path))
        .contextMenu {
            Button("Explore", action: actions.explore)
            Button("Show in Finder") { Finder.reveal(path) }
            Button("Quick Look") { QuickLook.toggle(path) }
            if let command { Button("Copy Command") { Finder.copy(command) } }
            if let remove = actions.remove {
                Divider()
                Button("Take Off This Page", action: remove)
            }
        }
        .accessibilityElement(children: .contain)
    }

    private func copy(_ command: String) {
        Finder.copy(command)
        copied = true
        Task {
            try? await Task.sleep(for: .seconds(1.5))
            copied = false
        }
    }

    /// Where it is, and the command that cleans it when a tool does.
    private var detail: String {
        let place = homeRelative(path)
        switch item?.action {
        case .command(let command)?: return "\(place) · runs \(command)"
        case .vacuum?: return "\(place) · compacts in place (VACUUM)"
        case .uninstall(_, let data)? where !data.isEmpty:
            return "\(place) · with \(data.count) data item\(data.count == 1 ? "" : "s"), always to the Trash"
        default: return place
        }
    }

    /// For a plainly safe place the knowledge base knows, how it comes
    /// back says more than "safe"; otherwise the verdict's own reason.
    private func verdict(_ item: PlanItem) -> String {
        if item.safety.level == .safe, let explanation { return explanation.whenRemoved }
        return item.safety.reason
    }
}

/// Rows of one app, tool or kind folded into one, or a big folder over
/// its parts. Opens in place.
struct CleanupFold<Rows: View>: View {
    let title: String
    let symbol: String
    let summary: String
    let bytes: Reclaim
    /// The rows' checkboxes; empty where each needs its own decision.
    var ticks: [Binding<Bool>] = []
    /// The one app everything in it waits for.
    var waitsFor: RunningApp?
    var quit: (RunningApp) -> Void = { _ in }
    /// The auto-clean rule for this kind of build folder, as a link.
    var rule: (title: String, help: String, open: () -> Void)?
    /// Search found something inside.
    var forceExpanded = false
    @ViewBuilder var rows: Rows

    @State private var expanded = false

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                if ticks.isEmpty {
                    Color.clear.frame(width: 22, height: 1)
                } else {
                    TickBox(name: title, sources: ticks)
                }
                Button {
                    Motion.with(Motion.layout) { expanded.toggle() }
                } label: {
                    HStack(spacing: 10) {
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 6) {
                                Image(systemName: symbol)
                                    .foregroundStyle(.secondary)
                                    .accessibilityHidden(true)
                                Text(title)
                            }
                            Text(summary)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }
                        DisclosureChevron(expanded: expanded)
                        Spacer(minLength: 8)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(title), \(summary)")
                .accessibilityValue(expanded ? "Expanded" : "Collapsed")
                .accessibilityHint("Shows what's in it")

                if let waitsFor {
                    Button("Quit \(waitsFor.name)") { quit(waitsFor) }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                        .help("Asks \(waitsFor.name) to quit; it can still ask you to save documents")
                }
                if let rule {
                    Button(rule.title, action: rule.open)
                        .buttonStyle(.borderless)
                        .font(.subheadline)
                        .foregroundStyle(Theme.sea)
                        .help(rule.help)
                }
                ReclaimColumn(reclaim: bytes, onDisk: bytes.most)
            }
            .padding(.vertical, Theme.Space.rowY)
            .rowHover()

            if expanded {
                VStack(spacing: 0) { rows }
                    .padding(.leading, 34)
                    .transition(.asymmetric(insertion: .opacity, removal: .opacity.animation(Motion.exit)))
            }
        }
        .onChange(of: forceExpanded, initial: true) { _, forced in
            if forced { expanded = true }
        }
    }
}

// MARK: Families

/// Groups related multi-item cleaner suggestions (Telegram, Claude, T3 Code,
/// Photos, Codex, Cursor, AgentHarness, Xcode, Android, AI Models, Docker)
/// so the Cleanup page stays short.
struct CleanerGroup: Identifiable, Sendable {
    let id: String
    let title: String
    let symbol: String
    let rows: [ScanResult]
    let bytes: Int64

    /// One row in a category section: either a single suggestion or a
    /// collapsible group of 2+ related suggestions.
    enum Entry: Identifiable {
        case single(ScanResult)
        case group(CleanerGroup)

        var id: String {
            switch self {
            case .single(let r): r.id
            case .group(let g): "group:" + g.id
            }
        }

        var bytes: Int64 {
            switch self {
            case .single(let r): r.reclaim.most
            case .group(let g): g.bytes
            }
        }
    }

    static func family(for result: ScanResult) -> (id: String, title: String, symbol: String)? {
        let name = result.target.name
        let path = result.target.path
        if name.hasPrefix("Telegram") || path.contains("ru.keepcoder.Telegram") {
            return ("telegram", "Telegram", "paperplane")
        }
        if name.hasPrefix("Claude") || path.contains("/.claude/") || path.contains("/Application Support/Claude")
            || path.contains("/claude/versions/") {
            return ("claude", "Claude", "sparkles")
        }
        if name.hasPrefix("T3 Code") || path.contains("/.t3/") || path.contains("/t3code") {
            return ("t3code", "T3 Code", "terminal")
        }
        if name.hasPrefix("Photos") || path.contains(".photoslibrary/") {
            return ("photos", "Photos Caches", "photo.on.rectangle")
        }
        if name.hasPrefix("Codex") || name.hasPrefix("Compact Codex") || path.contains("/.codex/") {
            return ("codex", "Codex", "chevron.left.forwardslash.chevron.right")
        }
        if name.hasPrefix("Cursor") || name.hasPrefix("Compact Cursor") || path.contains("/.cursor/") {
            return ("cursor", "Cursor", "cursorarrow.rays")
        }
        if name.hasPrefix("Grok") || path.contains("/.grok/") {
            return ("grok", "Grok", "bolt.horizontal")
        }
        if name.hasPrefix("AgentHarness") || path.contains("/AgentHarness/") {
            return ("agentharness", "AgentHarness", "cpu")
        }
        if name.hasPrefix("Ollama model:") || name.hasPrefix("Hugging Face ") || name.hasPrefix("LM Studio model:")
            || name.hasPrefix("MLX model:") {
            return ("ai-models", "Local AI Models", "brain")
        }
        if name.hasPrefix("Xcode archive:") || name.hasPrefix("Erase simulator:") || name.contains("Simulator") {
            return ("xcode-sim", "Xcode & Simulators", "hammer")
        }
        if name.hasPrefix("Unused Android") || name.hasPrefix("Older Android") || name.hasPrefix("Android ") {
            return ("android", "Android SDK & Emulators", "apps.iphone")
        }
        if name.hasPrefix("Docker") {
            return ("docker", "Docker & Buildx", "shippingbox")
        }
        if name.hasPrefix("Chrome ") {
            return ("chrome", "Google Chrome (Safe)", "globe")
        }
        if name.hasPrefix("Screen recording:") {
            return ("recordings", "Screen Recordings", "video")
        }
        return nil
    }

    /// Collapses families with 2+ items into expandable groups, sorted largest first.
    static func entries(from rows: [ScanResult]) -> [Entry] {
        var buckets: [String: (title: String, symbol: String, rows: [ScanResult])] = [:]
        var singles: [ScanResult] = []
        for row in rows {
            if let fam = family(for: row) {
                var bucket = buckets[fam.id] ?? (fam.title, fam.symbol, [])
                bucket.rows.append(row)
                buckets[fam.id] = bucket
            } else {
                singles.append(row)
            }
        }
        var result: [Entry] = singles.map { .single($0) }
        for (id, bucket) in buckets {
            if bucket.rows.count >= 2 {
                let sorted = bucket.rows.sorted { $0.reclaim.most > $1.reclaim.most }
                let total = Reclaim.total(sorted.map(\.reclaim)).most
                result.append(.group(CleanerGroup(id: id, title: bucket.title, symbol: bucket.symbol,
                                                 rows: sorted, bytes: total)))
            } else if let only = bucket.rows.first {
                result.append(.single(only))
            }
        }
        return result.sorted { $0.bytes > $1.bytes }
    }
}

// MARK: Unused app

/// An app nobody has opened in a while: what uninstalling it would free.
struct UnusedAppRow: View {
    let unused: UnusedApp
    let largest: Int64
    let item: PlanItem
    let planned: Bool
    let staleSpan: String
    var toggle: () -> Void = {}

    var body: some View {
        HStack(spacing: 12) {
            AddButton(added: added(item, planned), name: unused.app.name, action: toggle)
            Image(nsImage: Icons.icon(for: unused.app.path))
                .resizable()
                .frame(width: 24, height: 24)
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 2) {
                Text(unused.app.name)
                    .lineLimit(1)
                Text(detail)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .monospacedDigit()
                HStack(alignment: .firstTextBaseline, spacing: 5) {
                    SafetyMark(level: item.safety.level)
                    Text(note ?? item.safety.reason)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.subheadline)
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            SuggestionShareBar(fraction: largest > 0 ? Double(unused.bytes) / Double(largest) : 0)
            WhatIsThisButton(path: unused.app.path, level: item.safety.level)
            ByteColumn(bytes: unused.bytes)
        }
        .padding(.vertical, Theme.Space.rowY)
        .contentShape(Rectangle())
        .rowHover()
        .help(item.safety.reason)
        .contextMenu {
            Button("Show in Finder") { Finder.reveal(unused.app.path) }
            Button("Quick Look") { QuickLook.toggle(unused.app.path) }
            if unused.lock == .appManagement {
                Button("Open App Management Settings") {
                    if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_AppBundles") {
                        NSWorkspace.shared.open(url)
                    }
                }
            }
            if !unused.data.isEmpty {
                Button("Show Data in Finder") {
                    NSWorkspace.shared.activateFileViewerSelecting(unused.data.map { URL(fileURLWithPath: $0) })
                }
            }
        }
        .accessibilityElement(children: .contain)
    }

    private var detail: String {
        let opened = unused.lastUsed.map { "Last opened \($0.formatted(.relative(presentation: .named)))" }
            ?? "No record of being opened"
        let sizes = unused.dataBytes > 0
            ? "App \(unused.appBytes.bytes) + data \(unused.dataBytes.bytes)"
            : "App \(unused.appBytes.bytes)"
        // Apps of the same name in different folders (Python 3.12, 3.13).
        let folder = (unused.app.path as NSString).deletingLastPathComponent
        let inSubfolder = !AppLocations.standard.roots.contains(folder)
        return inSubfolder ? "\((folder as NSString).lastPathComponent) · \(opened) · \(sizes)" : "\(opened) · \(sizes)"
    }

    /// Why it can't simply go, or where it can come back from.
    private var note: String? {
        var notes: [String] = []
        switch unused.lock {
        case .admin: notes.append("Needs an administrator to remove")
        case .appManagement: notes.append("Needs App Management permission to remove")
        case nil: break
        }
        if unused.installsSystemComponents { notes.append("Installs system components") }
        if unused.fromAppStore { notes.append("Reinstall from the App Store") }
        return notes.isEmpty ? nil : notes.joined(separator: " · ")
    }
}

// MARK: Installer

/// A downloaded installer or disk image.
struct InstallerRow: View {
    let installer: Installer
    let largest: Int64
    let item: PlanItem
    let planned: Bool
    var toggle: () -> Void = {}
    var eject: () -> Void = {}

    var body: some View {
        HStack(spacing: 12) {
            // A mounted image is ejected first; it gets its add button after.
            AddButton(added: installer.mountedAs == nil ? added(item, planned) : nil,
                      name: installer.name, action: toggle)
            Image(nsImage: Icons.icon(for: installer.path))
                .resizable()
                .frame(width: 24, height: 24)
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 2) {
                Text(installer.name)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(detail)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            if installer.mountedAs != nil {
                Button("Eject", action: eject)
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .help("Eject this disk image so it can be cleaned")
            }
            SuggestionShareBar(fraction: largest > 0 ? Double(installer.bytes) / Double(largest) : 0)
            WhatIsThisButton(path: installer.path, level: item.safety.level)
            ByteColumn(bytes: installer.bytes)
        }
        .padding(.vertical, Theme.Space.rowY)
        .contentShape(Rectangle())
        .rowHover()
        .draggable(URL(fileURLWithPath: installer.path))
        .contextMenu {
            Button("Show in Finder") { Finder.reveal(installer.path) }
            Button("Quick Look") { QuickLook.toggle(installer.path) }
        }
        .accessibilityElement(children: .contain)
    }

    /// Most telling first; the folder is what gets cut when space runs out.
    private var detail: String {
        var parts: [String] = []
        if installer.mountedAs != nil { parts.append("Mounted") }
        if let added = installer.added { parts.append("Added \(added.formatted(.relative(presentation: .named)))") }
        if let app = installer.installedApp { parts.append("\(app) is installed") }
        parts.append(homeRelative((installer.path as NSString).deletingLastPathComponent))
        return parts.joined(separator: " · ")
    }
}

// MARK: Cleaned inside its own app

/// A library or download Ballast won't touch, because its app has to do it:
/// what it is, how, and the way there.
struct GuideRow: View {
    let location: MediaLocation
    var reveal: () -> Void = {}
    var openApp: () -> Void = {}

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            LookOnlyMark(help: "Cleaned from inside its app")
            VStack(alignment: .leading, spacing: 3) {
                Text(location.name)
                Text(homeRelative(location.path))
                    .font(.subheadline)
                    .foregroundStyle(Theme.pathText)
                    .lineLimit(1)
                    .truncationMode(.middle)
                VerdictLine(level: location.level, text: location.guidance ?? location.reason)
                HStack(spacing: 8) {
                    if let app = location.appName {
                        Button("Open \(app)", action: openApp)
                    }
                    Button("Show in Finder", action: reveal)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .padding(.top, 2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            WhatIsThisButton(path: location.path, level: location.level)
            ByteColumn(bytes: location.bytes, dimmed: true)
        }
        .padding(.vertical, Theme.Space.rowY)
        .rowHover()
        .accessibilityElement(children: .contain)
    }
}

// MARK: Section pieces

/// A quiet all-clear inside a section that was checked and is empty.
struct SectionAllClear: View {
    let text: String
    var action: (title: String, run: () -> Void)?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: "checkmark.circle")
                .foregroundStyle(Theme.sea)
                .accessibilityHidden(true)
            Text(text)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            if let action {
                Button(action.title, action: action.run)
                    .buttonStyle(.borderless)
                    .foregroundStyle(Theme.sea)
            }
        }
        .padding(.vertical, 12)
    }
}

/// "Show All 24" under a long section.
struct ShowMoreButton: View {
    let total: Int
    let expanded: Bool
    let toggle: () -> Void

    var body: some View {
        Button(expanded ? "Show Fewer" : "Show All \(total)", action: toggle)
            .buttonStyle(.borderless)
            .font(.callout.weight(.medium))
            .foregroundStyle(Theme.sea)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.leading, 34)
    }
}

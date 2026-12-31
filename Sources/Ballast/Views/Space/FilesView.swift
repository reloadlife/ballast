import SwiftUI

/// Folders, files and apps worth a look: the largest ones, copies of the
/// same file, leftover installers and apps nobody opens. What's added here
/// gathers in the dock and is cleaned on the Clean Up page.
struct FilesView: View {
    let model: AppModel
    let open: (Int64) -> Void
    @State private var showsAll: Set<SuggestionSectionID> = []

    private static let shortList = 8

    var body: some View {
        ScrollViewReader { scroll in
            ScrollView {
                VStack(alignment: .leading, spacing: Theme.Space.section) {
                    PageColumns {
                        if !model.hotspots.isEmpty {
                            LargestFoldersSection(model: model, spots: model.hotspots, open: open)
                        }
                        LargestFilesSection(model: model, list: model.largeFiles,
                                            locked: (model.overview?.lockedByPermissions ?? 0) + (model.overview?.lockedByPrivacy ?? 0),
                                            rescan: { Task { await model.fullScan() } },
                                            canRescan: !model.isBusyWithUserWork)
                    } trailing: {
                        DuplicatesSection(model: model).id(SuggestionSectionID.duplicates).counted(.duplicates, model)
                        installers.id(SuggestionSectionID.installers).counted(.installers, model)
                        unusedApps.id(SuggestionSectionID.unusedApps).counted(.unusedApps, model)
                    }
                }
                .frame(maxWidth: Theme.Space.pageMax, alignment: .leading)
                .padding(.horizontal, Theme.Space.pageX)
                .padding(.vertical, 24)
                .frame(maxWidth: .infinity)
            }
            .onChange(of: model.requestedFiles, initial: true) { _, section in
                guard let section else { return }
                model.requestedFiles = nil
                // After the sections are laid out.
                Task { Motion.with(Motion.layout) { scroll.scrollTo(section, anchor: .top) } }
            }
        }
    }

    private var installers: some View {
        let rows = model.installers
        return ChartSection(title: "Installers and disk images", note: "You can download them again if you need them.",
                            total: rows.isEmpty ? nil : rows.reduce(0) { $0 + $1.bytes }, padded: false) {
            if !rows.isEmpty {
                Button("Add All") {
                    Motion.with(Motion.feedback) {
                        for installer in rows where installer.mountedAs == nil && !model.isPlannedOrCovered(installer.path) {
                            let item = model.listItem(for: installer)
                            if item.safety.level != .blocked { model.toggle(item) }
                        }
                    }
                }
                .buttonStyle(.borderless)
                .foregroundStyle(Theme.sea)
                .help("Add every installer and disk image that isn't mounted")
            }
        } content: {
            list(rows, .installers, none: "No installers or disk images left in Downloads or on the Desktop.") { installer in
                InstallerRow(installer: installer, largest: rows.first?.bytes ?? 0,
                             item: model.listItem(for: installer), planned: model.isPlanned(installer.path),
                             toggle: { Motion.with(Motion.feedback) { model.toggle(model.listItem(for: installer)) } },
                             eject: { Task { await model.eject(installer) } })
            }
        }
    }

    private var unusedApps: some View {
        let rows = model.unusedApps
        return ChartSection(title: "Unused apps",
                            note: "Not opened for \(staleSpan). Uninstalling moves the app and its data to the Trash.",
                            total: rows.isEmpty ? nil : rows.reduce(0) { $0 + $1.bytes }, padded: false) {
            list(rows, .unusedApps, none: "You've opened every app in that time.") { unused in
                UnusedAppRow(unused: unused, largest: rows.first?.bytes ?? 0,
                             item: model.listItem(for: unused), planned: model.isPlanned(unused.app.path),
                             staleSpan: staleSpan,
                             toggle: { Motion.with(Motion.feedback) { model.toggle(model.listItem(for: unused)) } })
            }
        }
    }

    /// "6+ months", "1+ year": the stale threshold from Settings.
    private var staleSpan: String {
        let months = model.preferences.staleMonths
        guard months % 12 == 0 else { return "\(months)+ months" }
        return "\(months / 12)+ year\(months == 12 ? "" : "s")"
    }

    private func list<Item: Identifiable, Row: View>(_ rows: [Item], _ section: SuggestionSectionID, none: String,
                                                     @ViewBuilder row: @escaping (Item) -> Row) -> some View {
        let isLong = rows.count > Self.shortList + 2
        let open = !isLong || showsAll.contains(section)
        return VStack(spacing: 0) {
            if rows.isEmpty { SectionAllClear(text: none) }
            ForEach(Array((open ? rows : Array(rows.prefix(Self.shortList))).enumerated()), id: \.element.id) { index, element in
                VStack(spacing: 0) {
                    if index > 0 { Hairline(leading: 34) }
                    row(element)
                }
                .transition(.row)
            }
            if isLong {
                Hairline(leading: 34)
                ShowMoreButton(total: rows.count, expanded: open) {
                    Motion.with(open ? Motion.exit : Motion.layout) {
                        if open { showsAll.remove(section) } else { showsAll.insert(section) }
                    }
                }
            }
        }
        .padding(.horizontal, Theme.Space.inset)
    }
}

private extension View {
    /// Counted once per run, when the section first scrolls into view (the
    /// stack isn't lazy, so onAppear would count every section).
    func counted(_ section: SuggestionSectionID, _ model: AppModel) -> some View {
        onScrollVisibilityChange(threshold: 0.2) { visible in
            if visible { model.noteSectionViewed(section) }
        }
    }
}

import AppKit
import SwiftUI

/// Every repository and what it's costing: build output a build makes
/// again, and worktrees. Wide windows show the list and the open project
/// side by side, narrow ones show one at a time.
struct ProjectsView: View {
    let model: AppModel
    let explore: (String) -> Void
    @State private var tools = DeveloperToolsModel.shared
    @State private var projects: [Project]?
    @State private var selected: Project.ID?
    @AppStorage("projectSort") private var sort: Projects.Sort = .reclaim
    @State private var query = ""
    @FocusState private var searchFocused: Bool
    @State private var width: CGFloat = 0
    @State private var sleeping: [Project] = []
    @Environment(\.openSettings) private var openSettings

    /// Projects untouched this long are offered together.
    static let idleDays = 90
    private static let twoColumns: CGFloat = 780

    private var isWide: Bool { width >= Self.twoColumns }

    private var shown: [Project] {
        let needle = query.trimmingCharacters(in: .whitespaces)
        let matching = (projects ?? []).filter { needle.isEmpty || $0.path.localizedCaseInsensitiveContains(needle) }
        return Projects.sorted(matching, by: sort)
    }

    private var open: Project? { projects?.first { $0.id == selected } }

    /// Untouched projects with something to give back.
    private var idle: [Project] {
        (projects ?? []).filter { $0.isIdle(days: Self.idleDays) && !model.sleepable($0).isEmpty }
    }

    var body: some View {
        Group {
            if projects == nil {
                ToolPage {
                    ChartSection(title: "Finding projects", padded: false) {
                        SkeletonRows(count: 6).padding(.horizontal, Theme.Space.inset)
                    }
                }
            } else if projects?.isEmpty == true {
                EmptyChart(symbol: "folder.badge.gearshape", title: "No projects yet",
                           message: "Git repositories and folders with build output show up here after a scan. You can add one from anywhere.") {
                    Button("Add Repository…", action: choose).buttonStyle(.ink)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if isWide {
                HStack(spacing: 0) {
                    list.frame(width: min(max(width * 0.38, 320), 460))
                    Rectangle().fill(Theme.contour).frame(width: 1).ignoresSafeArea()
                    detail.frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            } else if open != nil {
                detail
            } else {
                list
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .searchable(text: $query, prompt: "Search Projects")
        .searchFocused($searchFocused)
        .onAppear { focusSearchIfRequested() }
        .onChange(of: model.searchRequested) { focusSearchIfRequested() }
        .task { if !tools.discovered { await tools.discover() } }
        .task(id: Key(stamp: model.cleanupStamp, count: model.total(in: .artifacts), repositories: tools.repositories,
                      worktrees: tools.worktrees.count)) { await gather() }
        // A wide window always has a project open beside the list.
        .onChange(of: isWide && selected == nil && projects?.isEmpty == false, initial: true) { _, needs in
            if needs { selected = shown.first?.id }
        }
        .confirmationDialog(sleepTitle, isPresented: Binding(get: { !sleeping.isEmpty }, set: { if !$0 { sleeping = [] } }),
                            titleVisibility: .visible, presenting: sleeping) { projects in
            Button("Move to Trash") { Task { await model.putToSleep(projects) } }
        } message: { projects in
            Text(sleepMessage(projects))
        }
    }

    private struct Key: Equatable {
        let stamp: Int
        let count: Int64
        let repositories: [String]
        let worktrees: Int
    }

    private func gather() async {
        let results = model.cleanup.filter { $0.target.category == .artifacts }
        let repositories = tools.repositories
        let found = await Task.detached(priority: .userInitiated) { Projects.onDisk(results, repositories: repositories) }.value
        guard !Task.isCancelled else { return }
        // Still looking: don't say there are none.
        if found.isEmpty, model.isScanning || !tools.discovered { return }
        Motion.with(Motion.layout) { projects = found }
        if let selected, !found.contains(where: { $0.id == selected }) { self.selected = nil }
    }

    private func focusSearchIfRequested() {
        guard model.searchRequested else { return }
        model.searchRequested = false
        Task { searchFocused = true }
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.prompt = "Add Repository"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        Task {
            await tools.loadWorktrees(url.path, addedByUser: true)
            selected = Paths.display(tools.repository)
        }
    }

    // MARK: Sleep

    private var sleepTitle: String {
        sleeping.count == 1 ? "Put \(sleeping[0].name) to sleep?" : "Put \(sleeping.count) projects to sleep?"
    }

    private func sleepMessage(_ projects: [Project]) -> String {
        let folders = projects.flatMap(model.sleepable)
        let reclaim = Reclaim.total(folders.map(\.reclaim))
        var text = "\(folders.count) build folder\(folders.count == 1 ? "" : "s") move\(folders.count == 1 ? "s" : "") to the Trash (\(reclaim.phrase ?? "size not known")). "
        if let least = reclaim.atLeast, !reclaim.isExact {
            text += least == 0 ? "Other projects share these files, so little may come back. " : "At least \(least.bytes) surely comes back; the rest is shared with other folders. "
        }
        text += "Your code and worktrees stay. The next install or build makes them again."
        if projects.count > 1 { text += "\n\n" + projects.map(\.name).sorted().joined(separator: ", ") }
        return text
    }

    // MARK: List

    private var list: some View {
        let shown = shown
        return VStack(spacing: 0) {
            HStack(spacing: 10) {
                Picker("Sort", selection: $sort) {
                    ForEach(Projects.Sort.allCases) { Text($0.rawValue).tag($0) }
                }
                .labelsHidden()
                .fixedSize()
                .accessibilityLabel("Sort")
                Spacer(minLength: 0)
                Menu("More", systemImage: "ellipsis") {
                    Button("Add Repository…", systemImage: "folder.badge.plus", action: choose)
                    Button("Find Repositories Again", systemImage: "magnifyingglass") { Task { await tools.discover() } }
                    Button("Auto-Clean Rules…", systemImage: "clock.arrow.circlepath") {
                        SettingsTab.select(.autoClean)
                        openSettings()
                    }
                }
                .menuIndicator(.hidden)
                .labelStyle(.iconOnly)
                .fixedSize()
                .help("Add a repository, or set auto-clean rules")
            }
            .padding(.horizontal, Theme.Space.inset)
            .padding(.vertical, 10)
            if !idle.isEmpty, query.isEmpty {
                IdleLine(projects: idle.count, reclaim: .total(idle.flatMap(model.sleepable).map(\.reclaim)),
                         busy: model.isBusyWithUserWork) { sleeping = idle }
            }
            ChartDivider()
            if shown.isEmpty {
                EmptyChart(symbol: "magnifyingglass", title: "Nothing matches “\(query)”", message: "Try part of a project's name or path.") {
                    Button("Clear Search") { query = "" }.buttonStyle(.bordered)
                }
                .frame(maxHeight: .infinity)
            } else {
                List(shown, selection: $selected) { project in
                    ProjectRow(project: project)
                        .contextMenu {
                            Button("Explore") { explore(project.path) }
                            Button("Show in Finder") { Finder.reveal(project.path) }
                        }
                }
                .listStyle(.inset)
                .scrollContentBackground(.hidden)
            }
        }
    }

    // MARK: Detail

    @ViewBuilder private var detail: some View {
        if let project = open {
            ProjectDetail(model: model, tools: tools, project: project, explore: explore,
                          back: isWide ? nil : { selected = nil }, sleep: { sleeping = [project] })
                .id(project.id)
        } else {
            EmptyChart(symbol: "sidebar.left", title: "No project open", message: "Choose one from the list.")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

/// "6 projects untouched for 3 months", and the button that cleans them
/// together.
struct IdleLine: View {
    let projects: Int
    let reclaim: Reclaim
    var busy = false
    var sleep: () -> Void = {}

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 1) {
                Text("\(projects) project\(projects == 1 ? "" : "s") untouched for 3 months")
                Text(figure).font(.subheadline).foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
            Button("Put to Sleep…", action: sleep)
                .buttonStyle(.bordered)
                .disabled(busy)
                .help("Moves their build folders to the Trash. Code and worktrees stay.")
        }
        .padding(.horizontal, Theme.Space.inset)
        .padding(.bottom, 12)
    }

    private var figure: String {
        if let least = reclaim.atLeast, !reclaim.isExact, let most = reclaim.upTo { return "\(least.bytes) to \(most.bytes) of build output" }
        return "\(reclaim.phrase ?? "Some") of build output"
    }
}

/// One project in the list: what it is, when it last changed, and what
/// cleaning it gives back.
struct ProjectRow: View {
    let project: Project

    var body: some View {
        HStack(alignment: .center, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(project.name).lineLimit(1).truncationMode(.middle)
                Text(detail)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 6)
            if project.folders.isEmpty {
                Text("Nothing to clean").font(.subheadline).foregroundStyle(.secondary)
            } else {
                ReclaimColumn(reclaim: project.reclaim, onDisk: project.folders.reduce(0) { $0 + $1.bytes })
            }
        }
        .padding(.vertical, 5)
        .help(homeRelative(project.path))
        .accessibilityElement(children: .combine)
    }

    private var detail: String {
        var parts = [project.changed.map { $0.formatted(.relative(presentation: .named, unitsStyle: .wide)) } ?? "Last change not known"]
        if project.worktrees > 0 { parts.append("\(project.worktrees) worktree\(project.worktrees == 1 ? "" : "s")") }
        return parts.joined(separator: " · ")
    }
}

/// An open project: Put to Sleep, its build folders, and its worktrees,
/// each checked with Git before it can be removed.
private struct ProjectDetail: View {
    let model: AppModel
    let tools: DeveloperToolsModel
    let project: Project
    let explore: (String) -> Void
    let back: (() -> Void)?
    let sleep: () -> Void
    @State private var removing: GitWorktree?
    /// The running build-folder search, so it can be cancelled.
    @State private var searching: (tree: GitWorktree, task: Task<Void, Never>)?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Theme.Space.section) {
                header
                if !project.folders.isEmpty { folders }
                if project.isRepository { worktrees }
            }
            .padding(.horizontal, Theme.Space.pageX)
            .padding(.vertical, 22)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .task {
            // Git lists worktrees when a project is opened, never before.
            if project.isRepository { await tools.loadWorktrees(project.path) }
        }
        .confirmationDialog("Remove this worktree permanently?",
                            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
                            titleVisibility: .visible, presenting: removing) { tree in
            Button("Remove Worktree", role: .destructive) { tools.removeWorktree(tree) }
        } message: { tree in
            Text("\(Paths.display(tree.path))\n\nGit checks the working copy again just before removing it. Its branch \(tree.branch == nil ? "" : "(\(tree.label)) ")stays. This doesn't use the Trash.")
        }
    }

    private var header: some View {
        let ready = model.sleepable(project)
        return VStack(alignment: .leading, spacing: 14) {
            if let back {
                Button("All Projects", systemImage: "chevron.backward", action: back)
                    .buttonStyle(.borderless)
                    .foregroundStyle(Theme.sea)
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(project.name).font(.title2.weight(.semibold)).textSelection(.enabled)
                Text(homeRelative(project.path))
                    .font(.callout)
                    .foregroundStyle(Theme.pathText)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
            }
            HStack(spacing: 10) {
                if !project.folders.isEmpty {
                    Button("Put to Sleep…", action: sleep)
                        .buttonStyle(.ink)
                        .disabled(ready.isEmpty || model.isBusyWithUserWork)
                        .help(ready.isEmpty ? "Nothing in it can go right now. Each folder says why."
                              : "Moves its build folders to the Trash. Code and worktrees stay.")
                }
                Button("Explore") { explore(project.path) }.buttonStyle(.bordered)
                Button("Show in Finder") { Finder.reveal(project.path) }.buttonStyle(.bordered)
            }
        }
    }

    private var folders: some View {
        VStack(alignment: .leading, spacing: 10) {
            heading("Build folders", "The next install or build makes them again. Tick some to clean only those.")
            VStack(spacing: 0) {
                ForEach(project.folders) { folder in
                    if folder.id != project.folders.first?.id { Hairline(leading: 34) }
                    CleanupRow(name: relative(folder.target.path), path: folder.target.path, bytes: folder.bytes,
                               reclaim: folder.reclaim, item: model.listItem(for: folder), tick: tick(folder),
                               covered: !model.isPlanned(folder.id) && model.isPlannedOrCovered(folder.id),
                               newest: folder.newest,
                               actions: CleanupRowActions(quit: { model.quit($0, toClean: [folder]) }, explore: { explore(folder.target.path) }))
                }
            }
            .padding(.horizontal, Theme.Space.inset)
            .chartSurface()
        }
    }

    private func tick(_ folder: ScanResult) -> Binding<Bool>? {
        model.listItem(for: folder).flatMap { $0.safety.level == .blocked ? nil : model.tick(folder) }
    }

    private func relative(_ path: String) -> String {
        path.hasPrefix(project.path + "/") ? String(path.dropFirst(project.path.count + 1)) : homeRelative(path)
    }

    private func heading(_ title: String, _ note: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.title3.weight(.semibold))
            Text(note).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 4)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }

    // MARK: Worktrees

    /// The model holds one repository's worktrees at a time.
    private var isLoaded: Bool { Paths.display(tools.repository) == project.path && !tools.worktrees.isEmpty }

    @ViewBuilder private var worktrees: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 12) {
                heading("Worktrees", "Git removes them for good, so one with changes, untracked or locked files, or ignored files that aren't build output, can't be removed here.")
                Spacer(minLength: 0)
                Button("Check Again", systemImage: "arrow.clockwise") { Task { await tools.loadWorktrees(project.path) } }
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .help("Read the worktrees again and recheck them")
            }
            status
            if isLoaded {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(tools.worktrees) { tree in
                        if tree.id != tools.worktrees.first?.id { ToolHairline().padding(.leading, Theme.Space.inset + 32) }
                        WorktreeRow(tree: tree, state: tools.state(of: tree),
                                    isFindingBuildFiles: searching != nil, isBusy: model.isBusyWithUserWork,
                                    clean: { startSearch(tree) }, remove: { removing = tree })
                            .transition(.row)
                    }
                }
                .padding(.vertical, 4)
                .chartSurface()
                .animation(Motion.animation(Motion.layout), value: tools.worktrees.map(\.id))
            } else if tools.isReadingWorktrees {
                SkeletonRows(count: 2).padding(.horizontal, Theme.Space.inset).chartSurface()
            }
        }
        .animation(Motion.animation(Motion.state), value: tools.git)
    }

    @ViewBuilder private var status: some View {
        if let searching {
            ToolActivityLine(activity: "Finding build folders in \(searching.tree.label)…", canCancel: true) { searching.task.cancel() }
        } else if let activity = tools.git.activity {
            ToolActivityLine(activity: activity, canCancel: tools.git.canCancel, cancel: { tools.cancelGit() })
        }
        ToolOutcomeLine(message: tools.git.message, failure: tools.git.failure, dismiss: { tools.reportGit() })
    }

    private func startSearch(_ tree: GitWorktree) {
        guard searching == nil else { return }
        searching = (tree, Task { await gatherBuildFolders(tree) })
    }

    private func gatherBuildFolders(_ tree: GitWorktree) async {
        defer { searching = nil }
        tools.reportGit()
        do {
            let folders = try await GitWorktrees.buildFoldersAsync(tree)
            try Task.checkCancellation()
            if folders.isEmpty {
                tools.reportGit(message: "No ignored build folders Ballast recognizes in \(tree.label). Explore shows everything else in it.")
            } else {
                await model.add(urls: folders)
                tools.reportGit(message: "Added \(folders.count) build \(folders.count == 1 ? "folder" : "folders") to Clean Up. The worktree and its source files stay.")
            }
        } catch is CancellationError {
            tools.reportGit(message: "Stopped looking for build folders. Nothing was added.")
        } catch {
            tools.reportGit(failure: "Couldn't look for build folders: \(error.localizedDescription)")
        }
    }
}

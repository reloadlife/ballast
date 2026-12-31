import AppKit
import SwiftUI
import Testing
@testable import Ballast

/// Fake data for the Cleanup page and Files.
private enum Fake {
    static let home = NSHomeDirectory()

    static func item(_ name: String, _ path: String, _ bytes: Int64, _ safety: Safety,
                     action: CleanAction = .remove, included: Bool = false) -> PlanItem {
        PlanItem(name: name, path: path, bytes: bytes, action: action, isDirectory: true, safety: safety, included: included)
    }

    static let slack = RunningApp(name: "Slack", bundleID: "com.tinyspeck.slackmacgap", pid: 1, bundlePath: "/Applications/Ballast Fake Slack.app")

    static let plan: [PlanItem] = [
        item("User caches", home + "/Library/Caches", 6_400_000_000, .safe("Rebuilt automatically when needed."), action: .contents),
        item("node_modules", home + "/projects/site/node_modules", 1_250_000_000, .safe("Comes back with npm install.")),
        item("Slack: Cache", home + "/Library/Application Support/Slack/Cache", 820_000_000,
             .quit(slack, "this folder")),
        item("Old exports", home + "/Movies/Old exports", 14_000_000_000,
             .caution("Big folder nothing has changed in for a year. Check it holds nothing you need.")),
        item("Uninstall Figma", "/Applications/Ballast Fake Figma.app", 610_000_000, .safe("Moved to the Trash with its data."),
             action: .uninstall(bundleID: "com.figma.Desktop", data: [home + "/Library/Application Support/Figma"])),
        item("npm cache", home + "/.npm", 2_100_000_000, .safe("npm downloads packages again when needed."),
             action: .command("npm cache clean --force")),
    ]

    static func result(_ name: String, _ path: String, _ bytes: Int64, _ category: Ballast.Category,
                       action: CleanAction? = .remove, newest: Int64 = 0, measured: Reclaim? = nil) -> ScanResult {
        ScanResult(target: Target(name: name, path: path, category: category, action: action), bytes: bytes, newest: newest,
                   measured: measured ?? (action == .remove || action == .contents ? .exactly(bytes) : nil))
    }

    static let appCaches: [AppCacheBreakdown] = [
        AppCacheBreakdown(bundleID: "com.tinyspeck.slackmacgap", name: "Slack", appPath: "/Applications/Ballast Fake Slack.app", folders: [
            AppCacheFolder(path: home + "/Library/Application Support/Slack/Cache", label: "Slack web cache",
                           bytes: 820_000_000, knowledgeID: nil),
            AppCacheFolder(path: home + "/Library/Caches/com.tinyspeck.slackmacgap", label: "Cache", bytes: 240_000_000,
                           knowledgeID: nil, coveredBy: home + "/Library/Caches"),
        ]),
        AppCacheBreakdown(bundleID: "com.spotify.client", name: "Spotify", appPath: "/Applications/Ballast Fake Spotify.app", folders: [
            AppCacheFolder(path: home + "/Library/Application Support/Spotify/PersistentCache", label: "Spotify's cache",
                           bytes: 1_900_000_000, knowledgeID: nil),
        ]),
    ]

    static let media: [MediaLocation] = [
        MediaLocation(id: "music.downloads|x", knowledgeID: "music.downloads", name: "Apple Music downloads",
                      path: home + "/Music/Music/Media.localized/Apple Music", bytes: 9_800_000_000, ownBytes: 9_800_000_000,
                      level: .blocked, reason: "Remove downloads in Music so the library stays in step.",
                      kind: .download, regenerates: "Downloaded songs stream again, or download again from your library.",
                      guidance: "In Music, select the songs or albums, then choose Remove Download.", appName: "Music",
                      action: nil, needsFullDiskAccess: false),
        MediaLocation(id: "fcp.render|x", knowledgeID: "video.fcp-render", name: "Final Cut Pro render files",
                      path: home + "/Movies/Final Cut Render Files", bytes: 4_200_000_000, ownBytes: 4_200_000_000,
                      level: .safe, reason: "Final Cut Pro renders them again when needed.",
                      kind: .cache, regenerates: "Final Cut Pro renders them again the next time you play the timeline.",
                      guidance: nil, appName: "Final Cut Pro", action: .remove, needsFullDiskAccess: false),
    ]

    static let report: CleanReport = {
        let done = plan[0...1].map { CleanOutcome(item: $0, error: nil, moves: [TrashMove(from: $0.path, to: home + "/.Trash/x")]) }
        let command = CleanOutcome(item: plan[5], error: nil, note: "Ran npm cache clean --force.")
        let failed = CleanOutcome(item: plan[3], error: "Permission denied. Ballast needs Full Disk Access to clean it.")
        return CleanReport(outcomes: done + [command, failed], freed: 9_750_000_000, movedToTrash: 7_650_000_000, record: nil)
    }()

    static let records: [CleanupRecord] = [
        CleanupRecord(permanent: false, items: [
            .init(name: "User caches", path: home + "/Library/Caches", bytes: 6_400_000_000,
                  moves: [TrashMove(from: "a", to: "b")]),
            .init(name: "node_modules", path: home + "/p/node_modules", bytes: 1_250_000_000, moves: [TrashMove(from: "c", to: "d")]),
        ]),
        CleanupRecord(permanent: true, auto: true, items: [
            .init(name: "target", path: home + "/rust/target", bytes: 3_300_000_000, moves: []),
        ]),
    ]
}

@Suite struct SuggestionsViewTests {
    /// Every candidate lands in exactly one group, by its verdict.
    @Test func linesSplitByVerdictThenFold() {
        let home = Fake.home
        let user = Fake.result("User caches", home + "/Library/Caches", 6_000, .caches, action: .contents)
        let inside = Fake.result("Slack: Cache", home + "/Library/Caches/com.slack", 240, .caches)
        let web = Fake.result("Slack web cache", home + "/Slack/Cache", 820, .caches)
        let gpu = Fake.result("Slack GPU cache", home + "/Slack/GPUCache", 90, .caches)
        var modules = Fake.result("node_modules", home + "/a/node_modules", 1_250, .artifacts)
        modules.kind = .nodeModules
        let old = Fake.result("Old exports", home + "/Movies/Old", 14_000, .stale)
        let photos = Fake.result("Photos", home + "/Pictures/Photos", 90_000, .personal, action: nil)
        let levels: [String: Safety.Level] = [user.id: .safe, inside.id: .safe, web.id: .quitFirst, gpu.id: .quitFirst,
                                              modules.id: .safe, old.id: .caution]
        let candidates = [
            CleanupCandidate(result: user, section: .caches), CleanupCandidate(result: inside, section: .caches, app: "Slack", parent: user.id),
            CleanupCandidate(result: web, section: .caches, app: "Slack"), CleanupCandidate(result: gpu, section: .caches, app: "Slack"),
            CleanupCandidate(result: modules, section: .artifacts), CleanupCandidate(result: old, section: .stale),
            CleanupCandidate(result: photos, section: .personal), CleanupCandidate(result: old, section: .stale),
        ]
        let picked = Fake.item("Movie", home + "/Desktop/movie.mov", 500, .caution("Yours."))
        let lines = CleanupLines.make(candidates, guides: [Fake.media[0]], picked: [picked, Fake.item("Old exports", old.id, 14_000, .safe("x"))]) { levels[$0.id] }

        #expect(lines[.ready]?.map(\.bytes) == [6_000, 1_250])
        if case .parts(_, let parts)? = lines[.ready]?.first?.content { #expect(parts.map(\.id) == [inside.id]) } else { Issue.record("caches hold their parts") }
        if case .group(_, _, let kind, _)? = lines[.ready]?.last?.content { #expect(kind == .nodeModules) } else { Issue.record("build folders fold by kind") }
        #expect(lines[.quitFirst]?.count == 1)
        #expect(lines[.quitFirst]?.first?.results.map(\.id) == [web.id, gpu.id])
        // What can be ticked first, then what can only be looked at; the
        // picked copy of a listed row isn't listed twice.
        #expect(lines[.yourCall]?.map(\.canTick) == [true, true, false, false])
        #expect(lines[.yourCall]?.map(\.bytes) == [14_000, 500, 9_800_000_000, 90_000])
    }

    /// The Trash is "safe" to empty but can't come back: it never sits with
    /// what does, and no bulk selection picks it.
    @Test func theTrashIsNeverPickedInBulk() {
        let trash = Fake.result("Trash", Fake.home + "/.Trash", 9_000, .caches, action: .emptyTrash)
        let cache = Fake.result("npm", Fake.home + "/.npm", 10, .caches)
        let lines = CleanupLines.make([trash, cache].map { CleanupCandidate(result: $0, section: .caches) }) { _ in .safe }
        #expect(lines[.ready]?.map(\.id) == [cache.id])
        #expect(lines[.yourCall]?.map(\.id) == [trash.id])
        #expect(!trash.isBulkSelectable && cache.isBulkSelectable)
    }

    @Test func filteringKeepsMatchingParts() {
        let rows = [Fake.result("site/node_modules", "/p/site/node_modules", 10, .artifacts), Fake.result("app/node_modules", "/p/app/node_modules", 20, .artifacts)]
        let line = CleanupLine(id: "g", content: .group(title: "Node packages", symbol: "x", kind: .nodeModules, rows: rows), bytes: 30)
        #expect(CleanupLines.filter([line], by: "site").first?.results.count == 1)
        #expect(CleanupLines.filter([line], by: "packages").first?.results.count == 2)
        #expect(CleanupLines.filter([line], by: "zzz").isEmpty)
        #expect(CleanupLines.filter([line], by: " ").count == 1)
    }

    /// The words on the confirmation match what the run does.
    @Test func consequencesSayWhatHappens() {
        let ready = Fake.plan.filter(\.isReady)
        let trash = CleanConsequences(ready, permanently: false)
        #expect(trash.trashed == 3 && trash.inPlace == 1 && !trash.isIrreversible)
        #expect(trash.confirm == "Clean")
        let gone = CleanConsequences(ready, permanently: true)
        // Uninstalls go to the Trash whatever is chosen.
        #expect(gone.deleted == 2 && gone.trashed == 1 && gone.isIrreversible)
        #expect(gone.confirm == "Clean and Delete Permanently")
        #expect(CleanConsequences([ready[0]], permanently: true).confirm == "Delete Permanently")
        #expect(CleanConsequences([ready[0]], permanently: false).confirm == "Move to Trash")
        let bin = CleanConsequences([Fake.item("Trash", Fake.home + "/.Trash", 5, .safe("x"), action: .emptyTrash)], permanently: false)
        #expect(bin.isIrreversible && bin.trashed == 0)
    }

    @Test func historyTrashCountsMovesWithoutTheDisk() {
        let trash = HistoryTrash(Fake.records[0])
        #expect(trash.trashed == 2)
        #expect(trash.pending == 0)
        #expect(HistoryTrash(Fake.records[1]).trashed == 0)
    }

    @Test func onlyCleaningRunsOfferStop() {
        #expect(CleaningProgress.canStop("Cleaning"))
        #expect(CleaningProgress.canStop("Cleaning 2 of 4"))
        #expect(CleaningProgress.canStop("Auto-cleaning"))
        #expect(!CleaningProgress.canStop("Putting back"))
        #expect(!CleaningProgress.canStop("Emptying the Trash"))
        #expect(!CleaningProgress.canStop(nil))
    }

    @Test func homeRelativeShortensOnlyTheHomeFolder() {
        #expect(homeRelative(Fake.home + "/Library/Caches") == "~/Library/Caches")
        #expect(homeRelative(Fake.home) == "~")
        #expect(homeRelative(Fake.home + "x/a") == Fake.home + "x/a")
        #expect(homeRelative("/opt/homebrew") == "/opt/homebrew")
    }
}

/// Renders the Cleanup page's and Files' pieces to PNGs for a visual
/// check. Opt-in: `BALLAST_SNAPSHOTS=/tmp/shots swift test --filter SuggestionsSnapshots`
@MainActor @Suite struct SuggestionsSnapshots {
    nonisolated static let folder = ProcessInfo.processInfo.environment["BALLAST_SNAPSHOTS"]

    @Test(.enabled(if: folder != nil)) func renderSuggestions() throws {
        let catalog = [
            Fake.result("User caches", Fake.home + "/Library/Caches", 6_400_000_000, .caches, action: .contents),
            Fake.result("npm cache", Fake.home + "/.npm", 2_100_000_000, .caches, action: .command("npm cache clean --force")),
            Fake.result("Xcode DerivedData", Fake.home + "/Library/Developer/Xcode/DerivedData", 11_200_000_000, .caches),
            Fake.result("site/node_modules", Fake.home + "/projects/site/node_modules", 2_280_000_000, .caches, measured: Reclaim(atLeast: 0, upTo: 2_280_000_000)),
            Fake.result("Homebrew", "/opt/homebrew", 16_600_000_000, .caches, action: .command("brew cleanup -s --prune=all")),
        ]
        func row(_ result: ScanResult, _ safety: Safety, ticked: Bool? = true, newest: Int64? = nil) -> some View {
            CleanupRow(name: result.target.name, path: result.target.path, bytes: result.bytes, reclaim: result.reclaim,
                       item: Fake.item(result.target.name, result.target.path, result.bytes, safety, action: result.target.action ?? .remove),
                       tick: ticked.map { Binding.constant($0) }, newest: newest, command: result.target.hint,
                       actions: CleanupRowActions(quit: { _ in }))
        }
        let safe = Safety.safe("Rebuilt automatically when needed.")
        let ready = VStack(spacing: 0) {
            row(catalog[2], safe)
            Hairline(leading: 34)
            CleanupFold(title: "Node packages", symbol: "shippingbox", summary: "2 folders · back with npm install",
                        bytes: Reclaim(atLeast: 310_000_000, upTo: 2_280_000_000), onDisk: 2_280_000_000, ticks: [.constant(true), .constant(false)],
                        rule: ("Auto-clean…", "", {}), forceExpanded: true) {
                Hairline()
                row(catalog[3], safe, newest: 1_700_000_000)
            }
            Hairline(leading: 34)
            row(catalog[1], safe, ticked: false)
            Hairline(leading: 34)
            row(catalog[4], safe)
        }
        let quit = CleanupFold(title: "Slack", symbol: "macwindow", summary: "2 items", bytes: .exactly(1_060_000_000), onDisk: 1_060_000_000,
                               ticks: [.constant(false)], waitsFor: Fake.slack) { EmptyView() }
        let yours = VStack(spacing: 0) {
            row(Fake.result("Old exports", Fake.home + "/Movies/Old exports", 14_000_000_000, .stale),
                .caution("Big folder nothing has changed in for a year. Check it holds nothing you need."), ticked: false, newest: 1_700_000_000)
            Hairline(leading: 34)
            GuideRow(location: Fake.media[0])
            Hairline(leading: 34)
            row(Fake.result("System cache", "/Library/Caches/x", 300_000_000, .caches), .blocked("macOS keeps this folder."), ticked: nil)
        }
        func board(_ width: CGFloat) -> some View {
            VStack(alignment: .leading, spacing: Theme.Space.section) {
                ForEach(CleanupGroup.allCases) { group in
                    VStack(alignment: .leading, spacing: 10) {
                        Text(group.title).font(.title3.weight(.semibold))
                        Text(group.note).font(.callout).foregroundStyle(.secondary)
                        Group {
                            switch group {
                            case .ready: ready
                            case .quitFirst: quit
                            case .yourCall: yours
                            }
                        }
                        .padding(.horizontal, Theme.Space.inset)
                        .chartSurface()
                    }
                }
                CleanupFooter(ready: Fake.plan.filter(\.isReady), waiting: 2, permanently: .constant(false))
                CleanupFooter(ready: [], waiting: 0, permanently: .constant(false))
                CleanupFooter(ready: Fake.plan.filter(\.isReady), waiting: 0, permanently: .constant(true))
            }
            .padding(Theme.Space.pageX)
            .frame(width: width)
            .background(Theme.water)
        }
        try render(board(900), name: "cleanup-page")
        try render(board(560), name: "cleanup-page-narrow")

        let working = CleaningProgressContent(title: "Cleaning 2 of 4", current: 1, measuring: false,
                                              items: Array(Fake.plan.filter(\.isReady).prefix(4)), stop: {}, scrolls: false)
            .frame(width: 620, height: 360)
            .background(Theme.water)
        let result = CleanResultView(report: Fake.report, canPutBack: true, putBackReport: nil, scrolls: false)
            .frame(width: 760, height: 760)
            .background(Theme.water)
        try render(working, name: "cleanup-working")
        try render(result, name: "cleanup-result")
    }

    @Test(.enabled(if: folder != nil)) func renderHistory() throws {
        let board = VStack(spacing: 0) {
            HistoryRow(record: Fake.records[0], trash: HistoryTrash(trashed: 2, pending: 2), putBackReport: nil)
            Hairline(leading: 46)
            HistoryRow(record: Fake.records[1], trash: HistoryTrash(Fake.records[1]),
                       putBackReport: PutBackReport(recordID: Fake.records[1].id, restored: 0,
                                                    problems: ["target is no longer in the Trash."]))
            Hairline(leading: 46)
            HistoryRow(record: Fake.records[0], trash: nil, putBackReport: nil)
        }
        .chartSurface(radius: Theme.Radius.row)
        .padding(24)
        .frame(width: 580)
        .background(Theme.water)
        try render(board, name: "cleanup-history")
    }

    /// Rows the main board leaves out: a mounted installer, an unused app
    /// that needs permission, and results with nothing freed or after Put Back.
    @Test(.enabled(if: folder != nil)) func renderMoreRows() throws {
        let unused = UnusedApp(app: AppBundle(path: "/Applications/Ballast Fake Keynote.app", name: "Keynote",
                                              bundleID: "com.apple.iWork.Keynote", groups: []),
                               lastUsed: Date.now.addingTimeInterval(-400 * 86_400), data: [Fake.home + "/Library/Containers/x"],
                               fromAppStore: true, lock: .appManagement, installsSystemComponents: false,
                               appBytes: 720_000_000, dataBytes: 40_000_000)
        let installer = Installer(path: Fake.home + "/Downloads/Ballast Fake Xcode.dmg", bytes: 3_100_000_000, isDirectory: false,
                                  added: Date.now.addingTimeInterval(-40 * 86_400), installedApp: "Xcode", mountedAs: "/dev/disk9")
        let board = VStack(alignment: .leading, spacing: Theme.Space.section) {
            ChartSection(title: "Installers & Disk Images", total: 3_100_000_000, padded: false) {
                InstallerRow(installer: installer, largest: 3_100_000_000,
                             item: Fake.item(installer.name, installer.path, installer.bytes, .safe("You can download it again.")),
                             planned: false)
                    .padding(.horizontal, Theme.Space.inset)
            }
            ChartSection(title: "Unused Apps", total: 760_000_000, padded: false) {
                UnusedAppRow(unused: unused, largest: 760_000_000,
                             item: Fake.item("Keynote", unused.app.path, unused.bytes, .blocked("Needs App Management permission."),
                                             action: unused.action),
                             planned: false, staleSpan: "1+ year")
                    .padding(.horizontal, Theme.Space.inset)
            }
        }
        .padding(Theme.Space.pageX)
        .frame(width: 860)
        .background(Theme.water)

        let trashOnly = CleanReport(outcomes: [CleanOutcome(item: Fake.plan[0], error: nil,
                                                            moves: [TrashMove(from: Fake.plan[0].path, to: "x")])],
                                    freed: 0, movedToTrash: 6_400_000_000, record: Fake.records[0])
        let putBack = CleanResultView(report: trashOnly, canPutBack: true,
                                      putBackReport: PutBackReport(recordID: Fake.records[0].id, restored: 1,
                                                                   problems: ["node_modules is no longer in the Trash."]),
                                      scrolls: false)
            .frame(width: 360, height: 560, alignment: .top)
            .background(Theme.water)
        let nothingFreed = CleanResultView(report: trashOnly, canPutBack: true, putBackReport: nil, scrolls: false)
            .frame(width: 360, height: 560, alignment: .top)
            .background(Theme.water)

        try render(board, name: "files-rows")
        try render(putBack, name: "cleanup-putback")
        try render(nothingFreed, name: "cleanup-nothing-freed")
    }

    private func render(_ view: some View, name: String) throws {
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            try ComponentSnapshots.render(view, name: "\(name)-\(appearance == .aqua ? "light" : "dark")", appearance: appearance)
        }
    }
}

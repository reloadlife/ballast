import Foundation
import Testing
@testable import Ballast

private let gb: Int64 = 1_000_000_000

private func app(_ name: String) -> AppResourceGroup {
    AppResourceGroup(id: name, name: name, bundlePath: nil, primaryPID: 1, pids: [1], cpuPercent: 300,
                     memoryBytes: 0, canTerminate: true, isGUIApp: true)
}

@Suite struct FindingTests {
    /// A healthy Mac with room: nothing to say.
    private func quiet() -> Finding.Inputs {
        Finding.Inputs(free: 200 * gb, total: 500 * gb, lowSpaceThreshold: 20 * gb)
    }

    private func check(_ id: String, _ state: HealthFinding.State, title: String = "Check") -> HealthFinding {
        HealthFinding(id: id, title: title, state: state, detail: "Detail", source: "test")
    }

    @Test func aHealthyMacHasNothingToSay() {
        #expect(Finding.all(quiet()).isEmpty)
        #expect(Finding.all(Finding.Inputs()).isEmpty, "Nothing is measured yet")
    }

    @Test func ranksComeInOrder() {
        var input = quiet()
        input.trash = 300 * gb
        input.ready = .exactly(4 * gb)
        input.load.memoryIsCritical = true
        #expect(Finding.all(input).map(\.kind) == [.memory, .ready, .trash])
        input.free = 5 * gb
        #expect(Finding.all(input).map(\.kind) == [.lowSpace, .memory, .trash], "Low space offers what's ready itself")
    }

    @Test func aFailingDriveLeadsAndCannotBeDismissed() {
        var input = quiet()
        input.free = gb
        input.health = LocalHealthReport()
        input.health?.storage = [check("disk0-smart", .attention), check("disk0-wear", .passed), check("capacity", .attention)]
        let all = Finding.all(input)
        #expect(all.map(\.kind) == [.drive, .lowSpace], "Low space is said once, and passed checks aren't said")
        #expect(all.allSatisfy { !$0.canDismiss && $0.rank == .atRisk })
    }

    @Test func lowSpaceOffersWhatIsReadyOnlyWhenItIsCertain() throws {
        var input = quiet()
        input.free = 5 * gb
        #expect(try #require(Finding.all(input).first).action == .largestFiles)
        input.ready = Reclaim(atLeast: 0, upTo: 9 * gb)
        #expect(try #require(Finding.all(input).first).action == .largestFiles)
        input.ready = Reclaim(atLeast: 8 * gb, upTo: 9 * gb)
        #expect(try #require(Finding.all(input).first).action == .reviewReady)
    }

    @Test func readySpaceNeverPromisesMoreThanIsCertain() throws {
        var input = quiet()
        input.readyCount = 3
        input.ready = Reclaim(atLeast: 31 * gb, upTo: 50 * gb)
        let finding = try #require(Finding.all(input).first)
        #expect(finding.title == "\((31 * gb).bytes) comes back safely")
        #expect(finding.why.contains((50 * gb).bytes))
        input.ready = Reclaim(atLeast: 0, upTo: 50 * gb)
        #expect(try #require(Finding.all(input).first).title.hasPrefix("Up to"))
    }

    @Test func whatNeedsAStepIsOrderedBySizeAfterMissingAccess() {
        var input = quiet()
        input.lockedByPrivacy = 4
        input.hasFullDiskAccess = false
        input.lockedByPermissions = 2
        input.quitFirst = .exactly(3 * gb)
        input.appsToQuit = ["Xcode"]
        input.trash = 12 * gb
        input.installers = (2, 5 * gb)
        input.unusedApps = (1, 8 * gb)
        input.stoppedTool = StoppedTool(name: "Docker", bytes: 40 * gb)
        input.health = LocalHealthReport()
        input.health?.security = [check("firewall", .attention, title: "Firewall")]
        #expect(Finding.all(input).map(\.kind)
            == [.access, .trash, .unusedApps, .installers, .quitFirst, .security, .startTool, .adminFolders])
    }

    @Test func smallThingsStayOffHome() {
        var input = quiet()
        input.trash = gb / 2
        input.installers = (1, gb / 2)
        input.ready = .exactly(50_000_000)
        input.quitFirst = .exactly(gb / 2)
        input.appsToQuit = ["Safari"]
        #expect(Finding.all(input).isEmpty)
    }

    @Test func idsAreUnique() {
        var input = quiet()
        input.load.apps = [.init(id: "a", name: "A", what: "x"), .init(id: "b", name: "B", what: "y")]
        input.health = LocalHealthReport()
        input.health?.storage = [check("one", .attention), check("two", .attention)]
        let ids = Finding.all(input).map(\.id)
        #expect(ids.count == 4 && Set(ids).count == 4)
    }

    @Test func notNowHidesUntilItIsOldOrClearlyWorse() throws {
        var input = quiet()
        input.trash = 10 * gb
        let trash = try #require(Finding.all(input).first)
        var dismissals = FindingDismissals()
        let start = Date(timeIntervalSince1970: 1_000_000)
        #expect(!dismissals.hides(trash, now: start))
        dismissals.dismiss(trash, now: start)
        #expect(dismissals.hides(trash, now: start + 29 * 86_400))
        #expect(!dismissals.hides(trash, now: start + 31 * 86_400))
        input.trash = 14 * gb
        #expect(dismissals.hides(try #require(Finding.all(input).first), now: start))
        input.trash = 15 * gb
        #expect(!dismissals.hides(try #require(Finding.all(input).first), now: start))
        let saved = try JSONDecoder().decode(FindingDismissals.self, from: JSONEncoder().encode(dismissals))
        #expect(saved == dismissals)
    }

    @Test func loadCountsOnlyOnceItLasts() {
        let hog = SystemCulprit(group: app("Hog"), severity: .critical, kind: .cpuHog, summary: "")
        var load = SustainedLoad()
        let start = Date(timeIntervalSince1970: 0)
        for second in stride(from: 0, to: 120, by: 6) {
            #expect(load.update([hog], pressure: .normal, at: start + Double(second)).apps.isEmpty)
        }
        #expect(load.update([hog], pressure: .normal, at: start + 120).apps.map(\.name) == ["Hog"])
        // One quiet sample, then back: still the same stretch.
        #expect(load.update([], pressure: .normal, at: start + 126).apps.count == 1)
        #expect(load.update([hog], pressure: .normal, at: start + 132).apps.count == 1)
        // A real break starts over.
        #expect(load.update([hog], pressure: .normal, at: start + 200).apps.isEmpty)
    }

    @Test func plentyOfMemoryInUseIsNotAProblem() {
        let big = SystemCulprit(group: app("Big"), severity: .critical, kind: .memoryHog, summary: "")
        var load = SustainedLoad()
        for second in stride(from: 0.0, through: 300, by: 10) {
            #expect(load.update([big], pressure: .normal, at: Date(timeIntervalSince1970: second)) == .init())
        }
    }
}

@Suite struct DestinationTests {
    /// Saved Shortcuts and `ballast://` links keep their names forever.
    @Test func everyOldNameOpensSomething() throws {
        #expect(Pane.allCases.map(\.rawValue)
            == ["Overview", "Explorer", "Suggestions", "System Monitor", "Health", "Homebrew", "Git Worktrees"])
        for (link, pane) in [("overview", Pane.overview), ("explorer", .explorer), ("cleanup", .cleanup), ("monitor", .monitor),
                             ("health", .health), ("homebrew", .homebrew), ("worktrees", .worktrees), ("whatever", .overview)] {
            #expect(Pane(link: try #require(URL(string: "ballast://\(link)"))) == pane)
        }
        #expect(Pane.overview.destination == Destination(.home))
        #expect(Pane.explorer.destination == Destination(.map))
        #expect(Pane.cleanup.destination == Destination(page: .cleanup))
        #expect(Pane.monitor.destination == Destination(.activity))
        #expect(Pane.homebrew.destination == Destination(.tools))
        #expect(Pane.worktrees.destination == Destination(.projects))
        #expect(Area.allCases.flatMap(\.screens) == Screen.allCases)
        #expect(Pane.health.destination == Destination(.home, page: .macChecks))
    }
}

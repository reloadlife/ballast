import SwiftUI
import Testing
@testable import Ballast

/// `BALLAST_SNAPSHOTS=/tmp/shots swift test --filter HomeSnapshots`
@MainActor @Suite(.enabled(if: ComponentSnapshots.folder != nil)) struct HomeSnapshots {
    private static let gb: Int64 = 1_000_000_000

    private static var report: LocalHealthReport {
        var report = LocalHealthReport()
        report.storage = [HealthFinding(id: "a", title: "SMART", state: .passed, detail: "", source: "")]
        report.security = ["FileVault", "Gatekeeper", "SIP"].map {
            HealthFinding(id: $0, title: $0, state: .passed, detail: "", source: "")
        }
        return report
    }

    /// A busy Mac: more findings than Home shows at once.
    private static var busy: Finding.Inputs {
        var input = Finding.Inputs(free: 73 * gb, total: 494 * gb, lowSpaceThreshold: 20 * gb)
        input.ready = Reclaim(atLeast: 31 * gb, upTo: 50 * gb)
        input.readyCount = 84
        input.quitFirst = .exactly(4_200_000_000)
        input.appsToQuit = ["Xcode", "Telegram"]
        input.trash = 12 * gb
        input.unusedApps = (3, 9 * gb)
        input.installers = (6, 5 * gb)
        input.stoppedTool = StoppedTool(name: "OrbStack", bytes: 38 * gb)
        input.lockedByPermissions = 7
        input.load.apps = [.init(id: "x", name: "Simulator", what: "used a lot of processor time")]
        return input
    }

    private func page(_ input: Finding.Inputs, segments: [DepthBar.Segment], width: CGFloat) -> some View {
        let all = Finding.all(input)
        return VStack(alignment: .leading, spacing: Theme.Space.section) {
            StorageHeader(name: "Macintosh HD", detail: "\((input.total - input.free).bytes) of \(input.total.bytes) used",
                          free: input.free, total: input.total, segments: segments,
                          isLow: input.free < input.lowSpaceThreshold, systemData: {}, onSelectCategory: { _ in })
            FindingsList(findings: Array(all.prefix(HomeView.shortList)), total: all.count, hidden: 1)
            MacChecksLine(report: Self.report, isChecking: false)
        }
        .frame(width: width)
        .padding(.horizontal, Theme.Space.pageX)
        .padding(.vertical, 24)
        .background(Theme.water)
    }

    @Test func renderHome() throws {
        try OverviewSnapshots.both(page(Self.busy, segments: OverviewSnapshots.segments, width: 860), name: "home")
    }

    /// The README's picture. Drawn by a real window, so its buttons show.
    @Test func renderReadme() throws {
        var input = Self.busy
        input.load = .init()
        // Adds up to what's used: 494 - 73 GB.
        let used: [(DepthBar.Category, Int64)] = [(.applications, 62), (.yourFiles, 190), (.caches, 31), (.build, 39), (.system, 87), (.trash, 12)]
        let segments = used.map { DepthBar.Segment(category: $0.0, bytes: $0.1 * Self.gb) }
        let view = page(input, segments: segments, width: 860)
        try Self.window(view, name: "readme")
    }

    /// Draws a view in a real window, light and dark: buttons and scroll
    /// views show, which `ImageRenderer` leaves out.
    static func window(_ view: some View, name file: String) throws {
        for (name, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            let host = NSHostingView(rootView: view.environment(\.colorScheme, name == "dark" ? .dark : .light))
            let window = NSWindow(contentRect: NSRect(origin: .zero, size: host.fittingSize), styleMask: .borderless, backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: appearance)
            window.contentView = host
            host.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: .now + 0.5)
            let size = host.bounds.size
            let bitmap = try #require(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(size.width) * 2, pixelsHigh: Int(size.height) * 2,
                                                       bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                                       colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)?.retagging(with: .sRGB))
            bitmap.size = size
            host.cacheDisplay(in: host.bounds, to: bitmap)
            let folder = try #require(ComponentSnapshots.folder)
            try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(file)-\(name).png"))
        }
    }

    @Test func renderAnswer() throws {
        let rows = [("Holiday 2023.mov", 9.4), ("Screen Recording.mov", 4.1), ("wedding-final.mp4", 1.2)].map {
            AskAnswer.Row(name: $0.0, path: "/Users/me/Movies/" + $0.0, bytes: Int64($0.1 * 1e9), kind: .file)
        }
        let answer = AskAnswer(title: "3 videos of 1 GB or more, not changed for 12 months, 14.7 GB together", rows: rows, screen: .files)
        try OverviewSnapshots.both(AskResult(answer: answer).padding(.horizontal, Theme.Space.inset).chartSurface()
            .frame(width: 860).padding(24).background(Theme.water), name: "answer")
    }

    @Test func renderLowAndNarrow() throws {
        var low = Self.busy
        low.free = 6 * Self.gb
        try OverviewSnapshots.both(page(low, segments: OverviewSnapshots.segments, width: 420), name: "home-low-narrow")
    }

    @Test func renderNothingToDo() throws {
        let quiet = Finding.Inputs(free: 200 * Self.gb, total: 494 * Self.gb, lowSpaceThreshold: 20 * Self.gb)
        try OverviewSnapshots.both(page(quiet, segments: Array(OverviewSnapshots.segments.prefix(3)), width: 860), name: "home-quiet")
    }
}

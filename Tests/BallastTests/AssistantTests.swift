import AppKit
import SwiftUI
import Testing
@testable import Ballast

@Suite struct AssistantTests {
    private let now = Date(timeIntervalSince1970: 1_800_000_000)
    private func file(_ name: String, gb: Double, months: Double) -> LargeFile {
        LargeFile(row: (1, 1, WalkFile(name: name, bytes: Int64(gb * 1e9), size: Int64(gb * 1e9),
                                       modified: Int64(1_800_000_000 - months * 30.5 * 86_400), inode: 1)), path: "/Users/me/" + name)
    }
    private func query(_ topic: AskQuery.Topic, kind: AskQuery.Kind = .any, gb: Double = 0, months: Int = 0, name: String = "") -> AskQuery {
        AskQuery(topic: topic, kind: kind, minimumGigabytes: gb, olderThanMonths: months, name: name)
    }
    private func answer(_ query: AskQuery) -> AskAnswer {
        let files = [file("trip.mov", gb: 4, months: 20), file("new.mov", gb: 9, months: 1), file("old.dmg", gb: 6, months: 30), file("clip.mp4", gb: 0.5, months: 20)]
        let folders = ["/p/node_modules", "/p/node_modules/a/node_modules"].map {
            AskAnswer.Row.Folder(name: "node_modules", path: $0, bytes: 5_000_000_000, modified: 0)
        }
        return .make(query, files: LargeFileList(files: files, isComplete: true), folders: folders, apps: [],
                     staleMonths: 6, cleanable: 0, free: 7_000_000_000, now: now)
    }

    @Test func filtersByKindSizeAndAge() {
        let found = answer(query(.files, kind: .video, gb: 1, months: 12))
        #expect(found.rows.map(\.name) == ["trip.mov"])
        #expect(found.title.hasPrefix("1 video of 1 GB or more"))
        #expect(answer(query(.files)).rows.map(\.name) == ["new.mov", "old.dmg", "trip.mov", "clip.mp4"], "largest first")
    }

    /// A folder with no known date is never called old.
    @Test func unknownAgeIsNotOld() {
        #expect(answer(query(.folders, months: 6)).rows.isEmpty)
        #expect(answer(query(.folders, name: "node_modules")).rows.map(\.path) == ["/p/node_modules"], "counted once, not again inside itself")
    }

    @Test func dropsFiltersTheQuestionNeverMentions() {
        let invented = query(.files, kind: .video, gb: 5, months: 12, name: "Holiday")
        #expect(invented.grounded(in: "show me big videos") == query(.files, kind: .video))
        let asked = invented.grounded(in: "holiday videos over 5 GB from a year ago")
        #expect(asked.minimumGigabytes == 5 && asked.olderThanMonths == 12 && asked.name == "Holiday")
        #expect(query(.files, name: "videos").grounded(in: "videos").name.isEmpty)
    }

    /// The model may describe a folder, never advise on deleting it.
    @Test func guessesNeverTalkAboutDeleting() {
        let figma = ["/Users/me/Library/Application Support/Figma"]
        #expect(Assistant.presentable("Figma keeps fonts here. It is safe to delete.", about: figma) == "Figma keeps fonts here.")
        #expect(Assistant.presentable("You can remove Figma.", about: figma) == nil)
        #expect(Assistant.presentable("Unclear.", about: figma) == nil)
        #expect(Assistant.presentable("It's likely made by Xcode and holds code files.", about: ["/Users/me/xq12", "a"]) == nil)
    }

    /// The real model, only when asked: `BALLAST_LIVE_MODEL=1 swift test --filter AssistantTests`
    @Test(.enabled(if: ProcessInfo.processInfo.environment["BALLAST_LIVE_MODEL"] != nil && Assistant.isAvailable))
    func liveModel() async throws {
        let cases: [(String, (AskQuery) -> Bool)] = [
            ("videos I haven't touched in a year", { $0.topic == .files && $0.kind == .video && $0.olderThanMonths == 12 }),
            ("files bigger than 5 GB", { $0.topic == .files && $0.minimumGigabytes == 5 }),
            ("where are my node_modules folders", { $0.topic == .folders && $0.name == "node_modules" }),
            ("which apps do I never open?", { $0.topic == .apps }),
            ("why is my mac so slow", { $0.topic == .slowMac }),
            ("what can I delete safely", { $0.topic == .whatCanBeCleaned }),
            ("what got bigger this week", { $0.topic == .whatGrew }),
            ("is my firewall on", { $0.topic == .security }),
            ("how much space is left", { $0.topic == .freeSpace }),
            ("old zip files and disk images", { $0.topic == .files && $0.kind == .diskImageOrArchive }),
            // Never used while wording the instructions.
            ("disk images larger than 8 gigs", { $0.topic == .files && $0.kind == .diskImageOrArchive && $0.minimumGigabytes == 8 }),
            ("movies older than 6 months", { $0.topic == .files && $0.kind == .video && $0.olderThanMonths == 6 }),
            ("what's eating my cpu", { $0.topic == .slowMac }),
            ("how big is my DerivedData", { $0.name == "DerivedData" }),
            ("programs I haven't opened for 2 years", { $0.topic == .apps && $0.olderThanMonths == 24 }),
            ("my docker virtual machine", { $0.kind == .virtualMachine }),
            ("homebrew packages", { $0.topic == .developerTools }),
            ("free up space", { $0.topic == .whatCanBeCleaned }),
            ("is my disk encrypted", { $0.topic == .security }),
            ("clean my mac", { $0.topic == .whatCanBeCleaned }),
            ("git repos", { $0.topic == .codeProjects }),
            ("recordings above 2 gb", { $0.topic == .files && $0.minimumGigabytes == 2 }),
            ("my fan is loud", { $0.topic == .slowMac }),
            ("where did my free space go since yesterday", { $0.topic == .whatGrew }),
        ]
        var wrong: [String] = []
        for (question, isRight) in cases {
            let query = try await Assistant.query(for: question)
            if !isRight(query) { wrong.append("\(question) → \(query)") }
        }
        print("MODEL \(cases.count - wrong.count)/\(cases.count)", wrong.joined(separator: "\n"))
        #expect(wrong.count <= 3, "\(wrong)")
        print("GUESS", await Assistant.guess(path: "~/Library/Application Support/Figma", contents: ["Cache", "DesktopProfile", "Fonts"]) ?? "nil")
        print("GUESS", await Assistant.guess(path: "~/xq12", contents: ["a", "b"]) ?? "nil")
    }

    /// Types into the real field, presses Return and waits for the answer.
    @MainActor @Test(.enabled(if: ProcessInfo.processInfo.environment["BALLAST_LIVE_MODEL"] != nil && Assistant.isAvailable))
    func liveField() async throws {
        let host = NSHostingView(rootView: AskSection(model: AppModel(), go: { _ in }, explore: { _ in }).frame(width: 860).padding(24).background(Theme.water))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 908, height: 200), styleMask: .titled, backing: .buffered, defer: false)
        window.contentView = host
        try await Task.sleep(for: .milliseconds(300))
        func find(_ view: NSView) -> NSTextField? { (view as? NSTextField).flatMap { $0.isEditable ? $0 : nil } ?? view.subviews.lazy.compactMap(find).first }
        let field = try #require(find(host))
        #expect(window.makeFirstResponder(field))
        let editor = try #require(field.currentEditor() as? NSTextView)
        editor.insertText("why is my mac so slow", replacementRange: NSRange(location: 0, length: 0))
        editor.insertNewline(nil)
        let empty = host.fittingSize.height
        for _ in 0..<40 where host.fittingSize.height <= empty { try await Task.sleep(for: .milliseconds(250)) }
        #expect(host.fittingSize.height > empty, "an answer opened under the field")
        if let folder = ComponentSnapshots.folder {
            window.setContentSize(host.fittingSize)
            try await Task.sleep(for: .milliseconds(500))
            let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: bitmap)
            try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: folder).appendingPathComponent("ask-live.png"))
        }
    }
}

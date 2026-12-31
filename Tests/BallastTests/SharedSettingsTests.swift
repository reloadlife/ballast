import Foundation
import Testing
@testable import Ballast

/// Settings changed by another process while the app is open.
@Suite struct SharedSettingsTests {
    private struct Box {
        let url = FileManager.default.temporaryDirectory.appending(path: "ballast-settings-\(UUID().uuidString)/settings.json")

        func remove() { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }

        /// As another process writes it: a new file over the old one.
        func write(_ json: String) throws {
            try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data(json.utf8).write(to: url, options: .atomic)
        }

        func object() throws -> [String: Any] {
            try #require(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
        }

        var store: SharedSettings<Preferences> { SharedSettings(url, defaults: Preferences()) }
    }

    @Test func aFolderProtectedElsewhereIsProtectedHere() throws {
        let box = Box()
        defer { box.remove() }
        let app = box.store
        #expect(app.current == Preferences())
        try box.write(#"{"protectedFolders": ["/Users/me/keep"]}"#)
        #expect(app.current.protectedFolders == ["/Users/me/keep"])
    }

    @Test func savingWritesOnlyWhatChangedHere() throws {
        let box = Box()
        defer { box.remove() }
        try box.write(#"{"staleMonths": 12, "fromANewerVersion": {"x": 1}}"#)
        let app = box.store
        let shown = app.current  // what the app's window has
        try box.write(#"{"staleMonths": 24, "protectedFolders": ["/keep"], "fromANewerVersion": {"x": 1}}"#)
        #expect(app.current.protectedFolders == ["/keep"])  // seen before the window has it
        var mine = shown
        mine.showMenuBarItem = false
        app.change(from: shown, to: mine)
        #expect(app.current.protectedFolders == ["/keep"] && !app.current.showMenuBarItem)
        // Changed again before the save.
        try box.write(#"{"staleMonths": 3, "protectedFolders": ["/keep", "/too"], "fromANewerVersion": {"x": 1}}"#)
        app.save()
        let file = try box.object()
        #expect(file["staleMonths"] as? Int == 3 && file["protectedFolders"] as? [String] == ["/keep", "/too"])
        #expect(file["showMenuBarItem"] as? Bool == false && file["fromANewerVersion"] != nil)
        #expect(box.store.current == app.current)
    }

    @Test func removingProtectionIsAChange() throws {
        let box = Box()
        defer { box.remove() }
        try box.write(#"{"protectedFolders": ["/keep"]}"#)
        let app = box.store
        var mine = app.current
        mine.protectedFolders = []
        app.change(from: app.current, to: mine)
        app.save()
        #expect(try box.object()["protectedFolders"] as? [String] == [])
        #expect(app.current.protectedFolders.isEmpty)
    }

    @Test func aBrokenFileForgetsNothing() throws {
        let box = Box()
        defer { box.remove() }
        try box.write(#"{"protectedFolders": ["/keep"]}"#)
        let app = box.store
        #expect(app.current.protectedFolders == ["/keep"])
        for broken in ["{ half", #"{"protectedFolders": 7}"#] {
            try box.write(broken)
            #expect(app.current.protectedFolders == ["/keep"])
        }
        // Saving puts what's known back, and the broken one aside.
        var mine = app.current
        mine.staleMonths = 24
        app.change(from: app.current, to: mine)
        app.save()
        #expect(box.store.current == mine)
        #expect(FileManager.default.fileExists(atPath: box.url.deletingPathExtension().path + ".unreadable.json"))
    }

    @Test func nothingIsWrittenWhenNothingChanged() throws {
        let box = Box()
        defer { box.remove() }
        try box.write(#"{"staleMonths":12}"#)
        let app = box.store
        app.save()
        #expect(try String(contentsOf: box.url, encoding: .utf8) == #"{"staleMonths":12}"#)
    }

    @Test func autoCleanRulesMergeOneByOne() throws {
        let box = Box()
        defer { box.remove() }
        let store = { SharedSettings(box.url, decode: AutoCleanSettings.read, defaults: AutoCleanSettings()) }
        let app = store(), shown = app.current
        var mine = shown
        mine.rules[0].enabled = true
        // Meanwhile elsewhere: another rule, and one for a kind of the future.
        let other = store()
        var theirs = other.current
        theirs.rules[1].days = 30
        other.change(from: other.current, to: theirs)
        other.save()
        var file = try box.object()
        file["rules"] = try #require(file["rules"] as? [[String: Any]]) + [["kind": "futureKind", "enabled": true]]
        try box.write(String(decoding: try JSONSerialization.data(withJSONObject: file), as: UTF8.self))

        app.change(from: shown, to: mine)
        app.save()
        let result = store().current
        #expect(result.rules[0].enabled && result.rules[1].days == 30)
        #expect(result.rules.count == ArtifactKind.allCases.count)
        #expect(try #require(try box.object()["rules"] as? [[String: Any]]).contains { $0["kind"] as? String == "futureKind" })
    }
}

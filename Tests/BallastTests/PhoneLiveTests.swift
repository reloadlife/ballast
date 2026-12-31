import Foundation
import Testing
@testable import Ballast

/// A real phone on the cable, read only: nothing is ever deleted here.
/// `BALLAST_LIVE_PHONE=1 swift test --filter PhoneLiveTests`, unlocked;
/// `BALLAST_LIVE_PHONE=android` waits for a phone that isn't Apple's (in PTP).
@MainActor @Suite(.enabled(if: ProcessInfo.processInfo.environment["BALLAST_LIVE_PHONE"] != nil)) struct PhoneLiveTests {
    @Test func readsAndCopiesOne() async throws {
        setvbuf(stdout, nil, _IOLBF, 0)
        let browser = PhoneBrowser()
        var last = PhoneStatus.none
        var seen: [String] = []
        browser.changed = { status in
            last = status
            // Kinds only: the device's name stays out of the log.
            let kind = String(String(describing: status).prefix { $0 != "(" })
            if seen.last != kind { seen.append(kind); print("PHONE", kind, Date.now.formatted(date: .omitted, time: .standard)) }
            if case .connected = status { browser.read() }
        }
        browser.start()
        // Long enough for someone to pick the phone up and unlock it.
        let wantsAndroid = ProcessInfo.processInfo.environment["BALLAST_LIVE_PHONE"] == "android"
        for _ in 0..<2000 {
            if wantsAndroid, browser.phone?.isApple != false {
                if let android = browser.phones.first(where: { !$0.isApple }) { browser.choose(android.id) }
                try await Task.sleep(for: .milliseconds(250))
                continue
            }
            if case .ready = last { break }
            if case .failed = last { break }
            try await Task.sleep(for: .milliseconds(250))
        }
        print("PHONE states", seen, last == .none ? "nothing found" : "")
        let phone = try #require(browser.phone, "no phone found")
        if wantsAndroid { try #require(!phone.isApple, "only an Apple device found") }
        guard case .ready = last else {
            Issue.record("not ready: \(seen)")
            return
        }
        let groups = PhoneGroups.make(phone.items)
        print("PHONE items", phone.items.count, "bytes", phone.items.reduce(0) { $0 + $1.bytes }.bytes, "zero-size", phone.items.count { $0.bytes == 0 },
              "undated", phone.items.count { $0.date == nil }, "duplicate ids", phone.items.count - Set(phone.items.map(\.id)).count)
        print("PHONE videos", groups.videos.count, "screenshots", groups.screenshots.count, "burst extras", groups.burstExtras.count,
              "bursts", Set(phone.items.compactMap(\.burst)).count, "canDelete", phone.canDelete, "iCloud", phone.usesICloudPhotos)
        let small = try #require(phone.items.filter { !$0.isVideo && $0.bytes > 0 }.min { $0.bytes < $1.bytes })
        var previews = 0
        for item in phone.items.prefix(30) {
            if await phone.thumbnail(item.id) != nil { previews += 1 } else { print("PHONE no preview", (item.name as NSString).pathExtension, item.bytes) }
        }
        print("PHONE previews", previews, "of", min(30, phone.items.count))
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("phone-live-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let outcome = await PhoneTransfer.run([small], on: phone, to: folder, thenDelete: false)
        print("PHONE copied", outcome.copied, "of", small.bytes, "problem", outcome.problem ?? "none")
        #expect(outcome.copied == 1 && outcome.deleted == 0)
    }
}

import Foundation
import Testing
@testable import Ballast

@MainActor @Suite struct PhoneTests {
    /// Writes real files, so "is the copy complete" is checked for real.
    private final class FakePhone: PhoneDevice {
        let name = "Test iPhone"
        var truncated: Set<String> = []
        var failing: Set<String> = []
        var refusesDelete: Set<String> = []
        private(set) var deleteCalls: [[String]] = []
        let sizes: [String: Int]
        init(_ items: [PhoneItem]) { sizes = Dictionary(uniqueKeysWithValues: items.map { ($0.id, Int($0.bytes)) }) }

        func copy(_ id: String, to folder: URL) async throws -> URL {
            if failing.contains(id) { throw PhoneError("unplugged") }
            let url = folder.appendingPathComponent(id)
            try Data(count: truncated.contains(id) ? 1 : sizes[id]!).write(to: url)
            return url
        }
        func delete(_ ids: [String]) async throws -> Set<String> {
            deleteCalls.append(ids)
            return Set(ids).subtracting(refusesDelete)
        }
        func thumbnail(_ id: String) async -> Data? { nil }
    }

    private func item(_ id: String, bytes: Int64 = 1000, video: Bool = false, burst: String? = nil, pick: Bool = false) -> PhoneItem {
        PhoneItem(id: id, name: id, bytes: bytes, date: nil, isVideo: video, burst: burst, isBurstPick: pick)
    }

    private func folder() throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("phone-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    /// The rule that keeps photos: only a full copy on the Mac lets the
    /// original go.
    @Test func deletesOnlyWhatWasCopiedInFull() async throws {
        let folder = try folder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let items = ["good", "cut", "lost", "stuck"].map { item($0) }
        let phone = FakePhone(items)
        phone.truncated = ["cut"]
        phone.failing = ["lost"]
        phone.refusesDelete = ["stuck"]
        let outcome = await PhoneTransfer.run(items, on: phone, to: folder, thenDelete: true)
        #expect(phone.deleteCalls == [["good", "stuck"]])
        #expect(outcome.copied == 2 && outcome.deleted == 1 && outcome.freed == 1000 && outcome.kept == 3)
        #expect(outcome.problem != nil)
    }

    @Test func copyingAloneOrCancelledDeletesNothing() async throws {
        let folder = try folder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let items = [item("a"), item("b")]
        let phone = FakePhone(items)
        _ = await PhoneTransfer.run(items, on: phone, to: folder, thenDelete: false)
        let cancelled = Task { @MainActor in
            withUnsafeCurrentTask { $0?.cancel() }
            return await PhoneTransfer.run(items, on: phone, to: folder, thenDelete: true)
        }
        #expect(await cancelled.value.copied == 0)
        #expect(phone.deleteCalls.isEmpty)
    }

    /// Names come from the device, so none may point outside the folder.
    @Test func deviceNamesStayInTheFolder() {
        func name(_ claimed: String?) -> String { PhoneTransfer.fileName(claimed, fallback: "Photo 1") }
        #expect(name("IMG_0001.HEIC") == "IMG_0001.HEIC" && name("Été 2026.mov") == "Été 2026.mov")
        #expect(name("../../.zshrc") == "Photo 1" && name("..") == "Photo 1" && name(".hidden") == "Photo 1")
        #expect(name("/etc/hosts") == "-etc-hosts" && name("a/../b") == "a-..-b" && name("a\0b") == "a-b")
        #expect(name(nil) == "Photo 1" && name("  ") == "Photo 1")
        let folder = URL(fileURLWithPath: "/tmp/photos")
        #expect(PhoneTransfer.isInside(folder.appendingPathComponent("a.mov"), folder))
        #expect(!PhoneTransfer.isInside(folder.appendingPathComponent("../a.mov"), folder))
        #expect(!PhoneTransfer.isInside(folder.appendingPathComponent("sub/a.mov"), folder))
    }

    @Test func groups() {
        let groups = PhoneGroups.make([
            item("small.MOV", bytes: 5, video: true), item("long.MOV", bytes: 900_000_000, video: true), item("longer.MOV", bytes: 2_000_000_000, video: true),
            item("IMG_1.PNG"), item("IMG_2.HEIC"),
            item("b1", burst: "x"), item("b2", burst: "x", pick: true), item("b3", burst: "x"),
            item("c1", burst: "y"), item("c2", burst: "y"),
        ])
        #expect(groups.videos.map(\.id) == ["longer.MOV", "long.MOV"])
        #expect(groups.screenshots.map(\.id) == ["IMG_1.PNG"])
        #expect(groups.burstExtras.map(\.id) == ["b1", "b3"], "never offers a whole burst when no pick is known")
        let shown = [groups.videos, groups.screenshots, groups.burstExtras, groups.others].flatMap { $0.map(\.id) }
        #expect(shown.count == Set(shown).count && !groups.others.isEmpty, "each item is in one group")
    }
}

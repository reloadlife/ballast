import AppKit
import Observation

/// The iPhone page's state: which phone is on the cable, what's on it,
/// what's ticked and what's running.
@MainActor @Observable final class PhoneModel {
    static let shared = PhoneModel()

    private(set) var status = PhoneStatus.none
    private(set) var items: [PhoneItem] = []
    private(set) var groups = PhoneGroups()
    private(set) var canDelete = false
    private(set) var usesICloudPhotos = false
    /// Every phone on a cable, to switch between.
    private(set) var phones: [(id: UUID, name: String)] = []
    private(set) var chosen: UUID?
    private(set) var isApple = true
    var ticked: Set<String> = []
    /// "Copying 3 of 12", while something runs.
    private(set) var activity: String?
    private(set) var outcome: PhoneOutcome?

    @ObservationIgnored private let browser = PhoneBrowser()
    @ObservationIgnored private var device: (any PhoneDevice)?
    @ObservationIgnored private var work: Task<Void, Never>?
    /// The page is open, so a phone plugged in now is read straight away.
    @ObservationIgnored private var isViewing = false
    @ObservationIgnored private var hasStarted = false

    /// Notices phones on the cable; asks nothing of them.
    func start() {
        guard !hasStarted else { return }
        hasStarted = true
        browser.changed = { [weak self] in self?.update($0) }
        browser.listed = { [weak self] in
            guard let self else { return }
            phones = browser.phones.map { ($0.id, $0.name) }
        }
        browser.start()
    }

    func beginViewing() {
        isViewing = true
        start()
        if case .connected = status { browser.read() }
    }

    func endViewing() { isViewing = false }

    func tryAgain() { browser.read() }

    /// Shows another phone. Not while something runs on this one.
    func choose(_ id: UUID) {
        guard activity == nil, id != chosen else { return }
        clear()
        browser.choose(id)
    }

    private func clear() {
        device = nil
        items = []
        ticked = []
        groups = PhoneGroups()
        outcome = nil
    }

    private func update(_ new: PhoneStatus) {
        if status != new { Motion.with(Motion.state) { status = new } }
        chosen = browser.phone?.id
        isApple = browser.phone?.isApple ?? true
        switch new {
        case .none: clear()
        case .connected:
            outcome = nil
            if isViewing { browser.read() }
        case .ready:
            device = browser.phone
            refresh()
        case .locked, .reading, .failed: break
        }
    }

    private func refresh() {
        guard let phone = browser.phone else { return }
        items = phone.items
        groups = .make(items)
        canDelete = phone.canDelete
        usesICloudPhotos = phone.usesICloudPhotos
        ticked.formIntersection(items.map(\.id))
    }

    var tickedItems: [PhoneItem] { items.filter { ticked.contains($0.id) } }

    func thumbnail(_ id: String) async -> NSImage? { await device?.thumbnail(id).flatMap(NSImage.init(data:)) }

    /// Asks where to, then copies; with `thenDelete`, originals go once
    /// their copies are complete.
    func copy(thenDelete: Bool) {
        let items = tickedItems
        guard let device, activity == nil, !items.isEmpty, let folder = Self.chooseFolder(items, from: device.name, moving: thenDelete) else { return }
        let bytes = items.reduce(0) { $0 + $1.bytes }
        let free = (try? folder.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]))?.volumeAvailableCapacityForImportantUsage ?? 0
        // Room to spare, so copying never fills the disk.
        guard free > bytes + 2_000_000_000 else {
            outcome = PhoneOutcome(kept: items.count, problem: "\(bytes.bytes) won't fit in \(folder.lastPathComponent): \(free.bytes) is free there")
            return
        }
        run {
            await PhoneTransfer.run(items, on: device, to: folder, thenDelete: thenDelete) { index in
                self.activity = "Copying \(index + 1) of \(items.count)"
            }
        }
    }

    func delete() {
        let items = tickedItems
        guard let device, activity == nil, !items.isEmpty else { return }
        run { await PhoneTransfer.delete(items, on: device) }
        activity = "Deleting \(items.count)"
    }

    func stop() { work?.cancel() }

    private func run(_ job: @escaping @MainActor () async -> PhoneOutcome) {
        outcome = nil
        activity = "Starting"
        work = Task {
            let result = await job()
            activity = nil
            refresh()
            Motion.with(Motion.state) {
                outcome = result
                if result.kept == 0 { ticked = [] }
            }
        }
    }

    private static func chooseFolder(_ items: [PhoneItem], from name: String, moving: Bool) -> URL? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.prompt = moving ? "Move Here" : "Copy Here"
        let size = items.reduce(0) { $0 + $1.bytes }.bytes
        let what = items.count == 1 ? "1 item (\(size))" : "\(items.count) items (\(size))"
        panel.message = moving
            ? "Choose where to move \(what) from \(name). Each one is deleted from \(name) after its copy here is complete."
            : "Choose where to copy \(what) from \(name)."
        panel.directoryURL = FileManager.default.urls(for: .picturesDirectory, in: .userDomainMask).first
        return panel.runModal() == .OK ? panel.url : nil
    }

    #if DEBUG
    /// For snapshots and tests: a page with no device behind it.
    static func preview(_ status: PhoneStatus, items: [PhoneItem] = [], canDelete: Bool = true, iCloud: Bool = false, isApple: Bool = true,
                        ticked: Set<String> = []) -> PhoneModel {
        let model = PhoneModel()
        model.hasStarted = true
        model.status = status
        model.items = items
        model.groups = .make(items)
        model.canDelete = canDelete
        model.usesICloudPhotos = iCloud
        model.ticked = ticked
        model.isApple = isApple
        return model
    }
    #endif
}

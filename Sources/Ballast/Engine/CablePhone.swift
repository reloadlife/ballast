import Foundation
import ImageCaptureCore
import UniformTypeIdentifiers

/// What `PhoneBrowser` tells the model.
enum PhoneStatus: Equatable {
    case none
    /// Plugged in; its library hasn't been asked for.
    case connected(String)
    /// Locked, or it hasn't been told to trust this Mac.
    case locked(String)
    case reading(String, percent: Int)
    case ready(String)
    case failed(String, String)

    var name: String? {
        switch self {
        case .none: nil
        case .connected(let name), .locked(let name), .reading(let name, _), .ready(let name), .failed(let name, _): name
        }
    }
}

/// Watches for phones on a cable and reads their photo libraries through
/// macOS's own camera support (what Image Capture uses). It can reach
/// photos and videos only: iOS lets no Mac app see app data, and an Android
/// phone is only seen while its USB mode is PTP.
@MainActor final class PhoneBrowser: NSObject {
    private let browser = ICDeviceBrowser()
    /// Every phone on a cable, in the order they came.
    private(set) var phones: [CablePhone] = []
    /// The one the page is about.
    private(set) var phone: CablePhone?
    /// The chosen phone's status.
    var changed: (PhoneStatus) -> Void = { _ in }
    var listed: () -> Void = {}

    /// Only notices devices; nothing is asked of them until `read()`.
    func start() {
        browser.delegate = self
        browser.browsedDeviceTypeMask = ICDeviceTypeMask(rawValue: ICDeviceTypeMask.camera.rawValue | ICDeviceLocationTypeMask.local.rawValue)!
        browser.start()
    }

    /// Opens the library. The phone asks its owner to trust this Mac the
    /// first time.
    func read() { phone?.open() }

    func choose(_ id: CablePhone.ID) {
        guard let next = phones.first(where: { $0.id == id }), next !== phone else { return }
        phone = next
        changed(next.status)
    }

    fileprivate func added(_ device: ICDevice) {
        // Memory cards are cameras too, but not on USB's camera protocol.
        // ponytail: a digital camera on USB counts as a phone; nothing tells it from an Android.
        guard let camera = device as? ICCameraDevice, !phones.contains(where: { $0.isSame(device) }),
              camera.transportType == "ICTransportTypeUSB" || CablePhone.isApple(camera) else { return }
        let new = CablePhone(camera) { [weak self] phone in if self?.phone === phone { self?.changed(phone.status) } }
        phones.append(new)
        listed()
        if phone == nil {
            phone = new
            changed(new.status)
        }
    }

    fileprivate func removed(_ device: ICDevice) {
        guard let index = phones.firstIndex(where: { $0.isSame(device) }) else { return }
        let gone = phones.remove(at: index)
        gone.unplugged()
        listed()
        guard gone === phone else { return }
        phone = phones.first
        changed(.none)
        if let phone { changed(phone.status) }
    }
}

/// ImageCaptureCore's objects aren't Sendable. Its delegates are called on
/// the main thread its browser was started on; blocks can come on any
/// queue, so they're marked `@Sendable` (Swift stops the app if one that
/// belongs to the main actor runs elsewhere) and everything crosses over in
/// one of these.
private struct Handoff<Value>: @unchecked Sendable { let value: Value }

private func onMain<Value>(_ value: Value, _ run: @escaping @MainActor (Value) -> Void) {
    let box = Handoff(value: value)
    DispatchQueue.main.async { MainActor.assumeIsolated { run(box.value) } }
}

extension PhoneBrowser: ICDeviceBrowserDelegate {
    nonisolated func deviceBrowser(_ browser: ICDeviceBrowser, didAdd device: ICDevice, moreComing: Bool) {
        onMain(device) { self.added($0) }
    }

    nonisolated func deviceBrowser(_ browser: ICDeviceBrowser, didRemove device: ICDevice, moreGoing: Bool) {
        onMain(device) { self.removed($0) }
    }
}

@MainActor final class CablePhone: NSObject, PhoneDevice, Identifiable {
    nonisolated let id = UUID()
    private let camera: ICCameraDevice
    private let changed: (CablePhone) -> Void
    private(set) var status = PhoneStatus.none
    let isApple: Bool
    private var files: [String: ICCameraFile] = [:]
    private(set) var items: [PhoneItem] = []
    private var ticker: Task<Void, Never>?
    private var unlockWatch: Task<Void, Never>?
    private var reread: Task<Void, Never>?
    /// Requests waiting for the phone. Unplugging fails them all, so none
    /// can wait forever.
    private var waiting: [UUID: (Error) -> Void] = [:]

    init(_ camera: ICCameraDevice, changed: @escaping (CablePhone) -> Void) {
        self.camera = camera
        self.changed = changed
        isApple = Self.isApple(camera)
        super.init()
        status = .connected(name)
        camera.delegate = self
    }

    static func isApple(_ camera: ICCameraDevice) -> Bool {
        let kind = "\(camera.productKind ?? "") \(camera.name ?? "")".lowercased()
        return ["iphone", "ipad", "ipod"].contains(where: kind.contains)
    }

    private func report(_ new: PhoneStatus) {
        status = new
        changed(self)
    }

    var name: String { camera.name.map { $0.trimmingCharacters(in: .whitespaces) }.flatMap { $0.isEmpty ? nil : $0 } ?? (isApple ? "iPhone" : "Phone") }
    /// Off while iCloud Photos is on: the phone then refuses deletions.
    var canDelete: Bool { camera.capabilities.contains(ICDeviceCapability.cameraDeviceCanDeleteOneFile.rawValue) && !camera.isLocked }
    var usesICloudPhotos: Bool { camera.iCloudPhotosEnabled }

    func isSame(_ device: ICDevice) -> Bool { device === camera }

    func open() {
        if camera.isAccessRestrictedAppleDevice { locked() }
        else { report(.reading(name, percent: 0)) }
        if camera.hasOpenSession { finishedReading() } else { camera.requestOpenSession() }
    }

    func unplugged() {
        ticker?.cancel()
        reread?.cancel()
        stopWatching()
        let all = waiting.values
        waiting = [:]
        for fail in all { fail(PhoneError("\(name) was disconnected")) }
    }

    /// macOS doesn't say when a phone that was locked at first is unlocked
    /// (seen on macOS 27.2). Opening the session again makes it look, so
    /// that's done every few seconds, but never while something is copied.
    private func locked() {
        ticker?.cancel()
        report(.locked(name))
        guard unlockWatch == nil else { return }
        unlockWatch = Task { [weak self] in
            while true {
                try? await Task.sleep(for: .seconds(3))
                guard !Task.isCancelled, let self else { return }
                guard waiting.isEmpty else { continue }
                camera.requestCloseSession(options: nil) { @Sendable [weak self] _ in
                    onMain(()) { if let self, self.unlockWatch != nil { self.camera.requestOpenSession() } }
                }
            }
        }
    }

    private func stopWatching() {
        unlockWatch?.cancel()
        unlockWatch = nil
    }

    private func beganReading() {
        stopWatching()
        ticker?.cancel()
        ticker = Task { [weak self] in
            while !Task.isCancelled, let self {
                if !self.camera.isAccessRestrictedAppleDevice {
                    self.report(.reading(self.name, percent: Int(self.camera.contentCatalogPercentCompleted)))
                }
                try? await Task.sleep(for: .milliseconds(500))
            }
        }
    }

    private func finishedReading() {
        stopWatching()
        ticker?.cancel()
        // Originals, not JPEG conversions, so sizes match what's copied.
        camera.mediaPresentation = .originalAssets
        // An item keeps its id while the phone keeps the object. Handles can't
        // be ids: an iPhone gives every photo the same one.
        let known = Dictionary(files.map { (ObjectIdentifier($0.value), $0.key) }, uniquingKeysWith: { first, _ in first })
        let old = files
        defer { withExtendedLifetime(old) {} }
        files = [:]
        items = (camera.mediaFiles ?? []).compactMap { item in
            guard let file = item as? ICCameraFile, !file.isLocked else { return nil }
            let id = known[ObjectIdentifier(file)] ?? UUID().uuidString
            files[id] = file
            return PhoneItem(id: id, name: file.originalFilename ?? file.name ?? "Untitled", bytes: Int64(file.fileSize),
                             date: file.exifCreationDate ?? file.creationDate, isVideo: file.uti.map(Self.isMovie) ?? (file.duration > 0),
                             duration: file.duration, burst: file.burstUUID.flatMap { $0.isEmpty ? nil : $0 },
                             isBurstPick: file.burstPicked || file.burstFavorite || file.firstPicked)
        }
        report(.ready(name))
    }

    /// Photos came or went after the list was read: new ones, or an Android
    /// that shows none until it's unlocked. They come in bursts, so one
    /// look follows the last of them.
    private func listChanged() {
        guard case .ready = status else { return }
        reread?.cancel()
        reread = Task { [weak self] in
            try? await Task.sleep(for: .seconds(1))
            if !Task.isCancelled { self?.finishedReading() }
        }
    }

    private static func isMovie(_ type: String) -> Bool { UTType(type)?.conforms(to: .movie) ?? false }

    // MARK: PhoneDevice

    private func request<Value: Sendable>(_ start: (@escaping @MainActor (Result<Value, Error>) -> Void) -> Void) async throws -> Value {
        try await withCheckedThrowingContinuation { continuation in
            let id = UUID()
            let finish: @MainActor (Result<Value, Error>) -> Void = { [weak self] result in
                // The first answer counts; the phone's own may come after it was unplugged.
                guard self?.waiting.removeValue(forKey: id) != nil else { return }
                continuation.resume(with: result)
            }
            waiting[id] = { continuation.resume(throwing: $0) }
            start(finish)
        }
    }

    func copy(_ id: String, to folder: URL) async throws -> URL {
        guard let file = files[id] else { throw PhoneError("It's no longer on \(name)") }
        let options: [ICDownloadOption: Any] = [
            .downloadsDirectoryURL: folder,
            .saveAsFilename: PhoneTransfer.fileName(file.originalFilename ?? file.name, fallback: "Photo \(id.prefix(8))"),
            .overwrite: false, .sidecarFiles: true,
        ]
        return try await request { finish in
            file.requestDownload(options: options) { @Sendable filename, error in
                let result: Result<URL, Error> = if let filename, error == nil {
                    .success(folder.appendingPathComponent(PhoneTransfer.fileName((filename as NSString).lastPathComponent, fallback: "")))
                } else {
                    .failure(PhoneError(error?.localizedDescription ?? "It couldn't be copied"))
                }
                onMain(result, finish)
            }
        }
    }

    func delete(_ ids: [String]) async throws -> Set<String> {
        guard canDelete else { throw PhoneError("\(name) doesn't let this Mac delete photos") }
        let targets = ids.compactMap { files[$0] }
        let deleted: Set<ObjectIdentifier> = try await request { finish in
            _ = camera.requestDeleteFiles(targets, deleteFailed: { @Sendable _ in }) { @Sendable result, error in
                let done = Set((result[.successful] ?? []).map { ObjectIdentifier($0) })
                onMain(done.isEmpty && error != nil ? .failure(PhoneError(error!.localizedDescription)) : .success(done), finish)
            }
        }
        let gone = Set(ids.filter { files[$0].map { deleted.contains(ObjectIdentifier($0)) } ?? false })
        for id in gone { files[id] = nil }
        items.removeAll { gone.contains($0.id) }
        return gone
    }

    func thumbnail(_ id: String) async -> Data? {
        guard let file = files[id] else { return nil }
        return try? await request { finish in
            file.requestThumbnailData(options: [.imageSourceThumbnailMaxPixelSize: 320]) { @Sendable data, error in
                onMain(data.map { .success($0) } ?? .failure(PhoneError(error?.localizedDescription ?? "No preview")), finish)
            }
        }
    }
}

extension CablePhone: ICCameraDeviceDelegate {
    nonisolated func device(_ device: ICDevice, didOpenSessionWithError error: Error?) {
        onMain(error) { error in
            if self.camera.isAccessRestrictedAppleDevice { self.locked() }
            else if let error { self.report(.failed(self.name, error.localizedDescription)) }
            else { self.beganReading() }
        }
    }

    nonisolated func deviceDidBecomeReady(withCompleteContentCatalog device: ICCameraDevice) { onMain(()) { self.finishedReading() } }

    nonisolated func cameraDeviceDidEnableAccessRestriction(_ device: ICDevice) {
        onMain(()) { self.locked() }
    }

    nonisolated func cameraDeviceDidRemoveAccessRestriction(_ device: ICDevice) {
        onMain(()) { if self.camera.hasOpenSession { self.beganReading() } else { self.open() } }
    }

    nonisolated func device(_ device: ICDevice, didCloseSessionWithError error: Error?) {}
    nonisolated func didRemove(_ device: ICDevice) {}
    nonisolated func cameraDevice(_ camera: ICCameraDevice, didAdd items: [ICCameraItem]) { onMain(()) { self.listChanged() } }
    nonisolated func cameraDevice(_ camera: ICCameraDevice, didRemove items: [ICCameraItem]) { onMain(()) { self.listChanged() } }
    nonisolated func cameraDevice(_ camera: ICCameraDevice, didRenameItems items: [ICCameraItem]) {}
    nonisolated func cameraDevice(_ camera: ICCameraDevice, didReceiveThumbnail thumbnail: CGImage?, for item: ICCameraItem, error: Error?) {}
    nonisolated func cameraDevice(_ camera: ICCameraDevice, didReceiveMetadata metadata: [AnyHashable: Any]?, for item: ICCameraItem, error: Error?) {}
    nonisolated func cameraDeviceDidChangeCapability(_ camera: ICCameraDevice) {}
    nonisolated func cameraDevice(_ camera: ICCameraDevice, didReceivePTPEvent eventData: Data) {}
}

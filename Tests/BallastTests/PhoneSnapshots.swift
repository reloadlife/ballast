import SwiftUI
import Testing
@testable import Ballast

/// `BALLAST_SNAPSHOTS=/tmp/shots swift test --filter PhoneSnapshots`
@MainActor @Suite(.enabled(if: ComponentSnapshots.folder != nil)) struct PhoneSnapshots {
    private static let items: [PhoneItem] = (0..<5).map {
        PhoneItem(id: "v\($0)", name: "IMG_\($0).MOV", bytes: Int64(4_200_000_000 / ($0 + 1)), date: .now, isVideo: true, duration: 312)
    } + (0..<3).map { PhoneItem(id: "s\($0)", name: "IMG_9\($0).PNG", bytes: 2_400_000, date: .now, isVideo: false) }
        + (0..<4).map { PhoneItem(id: "p\($0)", name: "IMG_7\($0).HEIC", bytes: 1_900_000, date: .now, isVideo: false) }

    private func page(_ phone: PhoneModel) -> some View {
        let backup = PhoneLeftover(name: "Backups", detail: "Finder › your device › Manage Backups removes old ones.", path: "/b", bytes: 38_000_000_000)
        return PhoneView(phone: phone, onMac: [backup]).content.frame(width: 860).padding(24).background(Theme.water)
    }

    @Test func render() throws {
        try OverviewSnapshots.both(page(.preview(.ready("Test iPhone"), items: Self.items, ticked: ["v0", "v2"])), name: "phone")
        try OverviewSnapshots.both(page(.preview(.none)), name: "phone-none")
        try OverviewSnapshots.both(page(.preview(.ready("Test Pixel"), items: Self.items, isApple: false)), name: "phone-android")
        try OverviewSnapshots.both(page(.preview(.ready("Test iPhone"), items: Self.items, canDelete: false, iCloud: true)), name: "phone-icloud")
    }
}

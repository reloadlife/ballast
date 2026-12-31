import SwiftUI

/// A phone on the cable: its largest videos, screenshots, burst leftovers
/// and the rest, to copy to the Mac, move there or delete. And what iPhones
/// leave behind on this Mac.
struct PhoneView: View {
    let phone: PhoneModel
    /// Backups and downloads on this Mac, largest first.
    var onMac: [PhoneLeftover] = []
    var explore: (String) -> Void = { _ in }
    @State private var confirmingDelete = false

    var body: some View {
        ScrollView {
            content
            .frame(maxWidth: Theme.Space.columnMax, alignment: .leading)
            .padding(.horizontal, Theme.Space.pageX)
            .padding(.vertical, 24)
            .frame(maxWidth: .infinity)
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if case .ready = phone.status { dock }
        }
        .onAppear { phone.beginViewing() }
        .onDisappear { phone.endViewing() }
        .confirmationDialog("Delete \(count(phone.ticked.count)) from \(phone.status.name ?? "the phone")?", isPresented: $confirmingDelete) {
            Button("Delete from \(phone.status.name ?? "the phone")", role: .destructive) { phone.delete() }
        } message: {
            Text("This frees \(tickedBytes.bytes) on the phone. They don't go to this Mac's Trash and may not be in \(phone.isApple ? "Recently Deleted" : "the phone's own trash"), so Ballast can't bring them back. To keep them, use Move to Mac.")
        }
    }

    /// Without its scroll view, which snapshots can't render.
    var content: some View {
        VStack(alignment: .leading, spacing: Theme.Space.section) {
            if phone.phones.count > 1 {
                Picker("Phone", selection: Binding { phone.chosen } set: { if let id = $0 { phone.choose(id) } }) {
                    ForEach(phone.phones, id: \.id) { Text($0.name).tag(Optional($0.id)) }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .fixedSize()
                .tint(Theme.control)
                .disabled(phone.activity != nil)
            }
            switch phone.status {
            case .none:
                EmptyChart(symbol: "cable.connector", title: "Connect a phone with a cable",
                           message: "Unlock it to see its photos and videos here. iPhone and iPad: tap Trust if it asks. Android: tap the USB notification and choose PTP.")
            case .connected(let name):
                EmptyChart(symbol: phone.isApple ? "iphone" : "smartphone", title: name, message: "Ready to read its photos and videos.") {
                    Button("Read \(name)") { phone.tryAgain() }.buttonStyle(.ink)
                }
            case .locked(let name):
                EmptyChart(symbol: "lock.iphone", title: "Unlock \(name)",
                           message: "Then tap Trust if it asks. Ballast goes on by itself.")
            case .failed(let name, let problem):
                EmptyChart(symbol: "exclamationmark.triangle", title: "\(name) couldn't be read", message: problem) {
                    Button("Try Again") { phone.tryAgain() }.buttonStyle(.ink)
                }
            case .reading(let name, let percent):
                VStack(alignment: .leading, spacing: 12) {
                    Text("Reading \(name)").font(.title2.weight(.semibold))
                    DepthProgress(fraction: Double(percent) / 100)
                    Text("Large libraries take a few minutes. Keep it unlocked.").foregroundStyle(.secondary)
                }
            case .ready(let name): library(name)
            }
            if !onMac.isEmpty { leftovers }
        }
    }

    private var tickedBytes: Int64 { phone.tickedItems.reduce(0) { $0 + $1.bytes } }
    private func count(_ number: Int) -> String { number == 1 ? "1 item" : "\(number.formatted()) items" }

    @ViewBuilder private func library(_ name: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(phone.items.reduce(0) { $0 + $1.bytes }.bytes)
                .font(Theme.hero(72))
                .lineLimit(1)
                .minimumScaleFactor(0.5)
            Text("of photos and videos on \(name)").font(.title3.weight(.medium))
            Text("\(count(phone.items.count)). \(phone.isApple ? "iOS doesn't show apps or messages to a Mac; Settings › General › iPhone Storage does." : "Apps and other files are in Settings › Storage on the phone.")")
                .foregroundStyle(.secondary)
        }
        if !phone.canDelete {
            Label {
                Text(phone.usesICloudPhotos
                     ? "iCloud Photos is on, so \(name) lets this Mac copy but not delete, and photos kept only in iCloud may not be listed. Photos you delete on the phone leave iCloud too."
                     : "\(name) lets this Mac copy but not delete right now. Unlock it and try again.")
                .fixedSize(horizontal: false, vertical: true)
            } icon: {
                Image(systemName: phone.usesICloudPhotos ? "icloud" : "lock").foregroundStyle(.secondary)
            }
            .padding(Theme.Space.inset)
            .frame(maxWidth: .infinity, alignment: .leading)
            .chartSurface()
        }
        if phone.items.isEmpty { SectionAllClear(text: phone.isApple ? "No photos or videos." : "No photos or videos. If the phone is locked, unlock it.") }
        PhoneGrid(phone: phone, title: "Large videos", note: "100 MB or more, largest first.", items: phone.groups.videos)
        PhoneGrid(phone: phone, title: "Screenshots", note: "Oldest first. Images saved as PNG from apps are here too.", items: phone.groups.screenshots)
        PhoneGrid(phone: phone, title: "Burst leftovers", note: "The other frames of each burst. The one Photos shows isn't here.", items: phone.groups.burstExtras)
        PhoneGrid(phone: phone, title: phone.groups.others.count == phone.items.count ? "All photos and videos" : "Everything else",
                  note: "Largest first.", items: phone.groups.others)
    }

    private var leftovers: some View {
        ChartSection(title: "On this Mac", note: "What iPhones and iPads leave here.", total: onMac.reduce(0) { $0 + $1.bytes }) {
            ForEach(onMac) { item in
                if item.id != onMac.first?.id { ChartDivider() }
                HStack(spacing: 12) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(item.name).fontWeight(.medium)
                        Text(item.detail).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 12)
                    Text(item.bytes.bytes).fontWeight(.semibold).monospacedDigit()
                    WhatIsThisButton(path: item.path)
                    Button("Show in Disk") { explore(item.path) }.buttonStyle(.bordered)
                }
                .padding(.vertical, 8)
            }
        }
    }

    private var dock: some View {
        HStack(spacing: 12) {
            if let activity = phone.activity {
                ProgressView().controlSize(.small)
                Text(activity).monospacedDigit()
                Spacer()
                Button("Stop") { phone.stop() }.buttonStyle(.bordered)
            } else {
                VStack(alignment: .leading, spacing: 2) {
                    Text(phone.ticked.isEmpty ? "Nothing ticked" : "\(count(phone.ticked.count)), \(tickedBytes.bytes)")
                        .fontWeight(.semibold)
                        .monospacedDigit()
                    if let outcome = phone.outcome { Text(summary(outcome)).font(.callout).foregroundStyle(.secondary) }
                }
                Spacer()
                if let folder = phone.outcome?.folder, phone.outcome?.copied ?? 0 > 0 {
                    Button("Show Copies") { NSWorkspace.shared.open(folder) }.buttonStyle(.bordered)
                }
                Group {
                    if phone.canDelete {
                        Button("Delete…") { confirmingDelete = true }.buttonStyle(.bordered)
                        Button("Copy to Mac…") { phone.copy(thenDelete: false) }.buttonStyle(.bordered)
                        Button("Move to Mac…") { phone.copy(thenDelete: true) }.buttonStyle(.ink)
                            .help("Copies to a folder you choose, then deletes from the phone what was copied in full")
                    } else {
                        Button("Copy to Mac…") { phone.copy(thenDelete: false) }.buttonStyle(.ink)
                    }
                }
                .disabled(phone.ticked.isEmpty)
            }
        }
        .padding(.horizontal, Theme.Space.pageX)
        .padding(.vertical, 12)
        .background(Theme.water)
        .overlay(alignment: .top) { ChartDivider() }
    }

    private func summary(_ outcome: PhoneOutcome) -> String {
        var parts: [String] = []
        if outcome.copied > 0 { parts.append("\(count(outcome.copied)) copied") }
        if outcome.deleted > 0 { parts.append("\(outcome.freed.bytes) freed on the phone") }
        if outcome.kept > 0 { parts.append("\(count(outcome.kept)) left on the phone") }
        if let problem = outcome.problem { parts.append(problem) }
        return parts.isEmpty ? "Stopped" : parts.joined(separator: ". ") + "."
    }
}

/// Something of an iPhone's on this Mac.
struct PhoneLeftover: Identifiable, Equatable, Sendable {
    let name: String
    let detail: String
    let path: String
    let bytes: Int64
    var id: String { path }

    /// Looked up in the index, so nothing is walked.
    static func find(home: String = NSHomeDirectory()) async -> [PhoneLeftover] {
        await Task.detached(priority: .userInitiated) {
            guard let index = IndexLookup() else { return [] }
            return [
                ("Backups", "Finder › your device › Manage Backups removes old ones.", "Library/Application Support/MobileSync/Backup"),
                ("iOS downloads", "Installers for updates and restores. Finder downloads them again when needed.", "Library/iTunes/iPhone Software Updates"),
                ("Xcode device support", "Xcode copies it again when you connect that iOS version.", "Library/Developer/Xcode/iOS DeviceSupport"),
            ].compactMap { name, detail, path in
                let full = home + "/" + path
                guard let bytes = index.size(of: full), bytes >= 1_000_000 else { return nil }
                return PhoneLeftover(name: name, detail: detail, path: full, bytes: bytes)
            }
            .sorted { $0.bytes > $1.bytes }
        }.value
    }
}

/// Pictures to tick. A few rows first; the rest on demand. Not there at
/// all when it has nothing.
private struct PhoneGrid: View {
    let phone: PhoneModel
    let title: String
    let note: String
    let items: [PhoneItem]
    @State private var showsAll = false

    private static let short = 12
    private var allTicked: Bool { items.allSatisfy { phone.ticked.contains($0.id) } }

    var body: some View {
        if !items.isEmpty {
            ChartSection(title: title, note: note, total: items.reduce(0) { $0 + $1.bytes }) {
                Button(allTicked ? "Untick All" : "Tick All \(items.count)") {
                    if allTicked { phone.ticked.subtract(items.map(\.id)) } else { phone.ticked.formUnion(items.map(\.id)) }
                }
                .buttonStyle(.borderless)
                .foregroundStyle(Theme.sea)
            } content: {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 130, maximum: 190), spacing: 12)], spacing: 14) {
                    ForEach(showsAll ? items : Array(items.prefix(Self.short))) { item in
                        PhoneTile(phone: phone, item: item)
                    }
                }
                if items.count > Self.short {
                    Button(showsAll ? "Show Fewer" : "Show All \(items.count)") { showsAll.toggle() }
                        .buttonStyle(.borderless)
                        .foregroundStyle(Theme.sea)
                        .padding(.top, 12)
                }
            }
            .disabled(phone.activity != nil)
        }
    }
}

private struct PhoneTile: View {
    let phone: PhoneModel
    let item: PhoneItem
    @State private var image: NSImage?
    private var isOn: Bool { phone.ticked.contains(item.id) }

    var body: some View {
        Button {
            if isOn { phone.ticked.remove(item.id) } else { phone.ticked.insert(item.id) }
        } label: {
            VStack(alignment: .leading, spacing: 6) {
                Theme.shoal
                    .aspectRatio(4 / 3, contentMode: .fit)
                    .overlay {
                        if let image {
                            Image(nsImage: image).resizable().scaledToFill()
                        } else {
                            Image(systemName: item.isVideo ? "video" : "photo").font(.title2).foregroundStyle(.tertiary)
                        }
                    }
                    .clipShape(.rect(cornerRadius: Theme.Radius.tile))
                    .overlay { RoundedRectangle(cornerRadius: Theme.Radius.tile).strokeBorder(isOn ? Theme.accent : Theme.contour, lineWidth: isOn ? 3 : 1) }
                    .overlay(alignment: .topTrailing) {
                        Image(systemName: isOn ? "checkmark.square.fill" : "square")
                            .font(.title3)
                            .foregroundStyle(isOn ? Theme.onAccent : .white, isOn ? Theme.accent : .white)
                            .background(.black.opacity(isOn ? 0 : 0.5), in: .rect(cornerRadius: 4))
                            .padding(7)
                    }
                HStack {
                    Text(item.bytes.bytes).fontWeight(.semibold)
                    Spacer(minLength: 4)
                    if item.isVideo, item.duration > 0 {
                        Text(Duration.seconds(item.duration), format: .time(pattern: .minuteSecond)).foregroundStyle(.secondary)
                    }
                }
                .font(.callout)
                .monospacedDigit()
                Text(item.date?.formatted(date: .abbreviated, time: .omitted) ?? item.name)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .help(item.name)
        .accessibilityLabel("\(item.name), \(item.bytes.bytes)")
        .accessibilityAddTraits(isOn ? [.isButton, .isSelected] : .isButton)
        .task { if image == nil { image = await phone.thumbnail(item.id) } }
    }
}

/// The page as the window shows it, with this Mac's leftovers looked up.
struct PhonePage: View {
    let explore: (String) -> Void
    @State private var onMac: [PhoneLeftover] = []

    var body: some View {
        PhoneView(phone: .shared, onMac: onMac, explore: explore)
            .task { onMac = await PhoneLeftover.find() }
    }
}

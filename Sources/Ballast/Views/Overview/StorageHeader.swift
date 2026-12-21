import SwiftUI

/// The figures the storage header and the "can be cleaned" panel show. A
/// plain value, so the Overview can hold them for the drop moment (see
/// DropHold) and previews and snapshots can pass fake ones.
struct StorageFigures: Equatable {
    var segments: [DepthBar.Segment] = []
    var free: Int64 = 0
    var total: Int64 = 0
    var reclaimable: Int64 = 0
    var trash: Int64 = 0
    /// The drop the bar last played. Held with the rest, so its token
    /// never steps back: a hold that lets go quietly must not hand the bar
    /// an older token than it shows, or the bar replays that old drop.
    var drain: DepthBar.Drain?

    var used: Int64 { max(total - free, 0) }
}

/// The top composition of an Overview: disk identity + live hover readout at
/// the left, upright tabular available-space hero at the right, an interactive
/// DepthBar with a signature waterline marker, and clickable category legend
/// chips synchronized with the bar.
struct StorageHeader: View {
    let name: String
    /// "412 GB of 994 GB used", plus a format line on other drives.
    let detail: String
    /// Nil for a drive that isn't connected: there's nothing to measure.
    let free: Int64?
    let total: Int64
    let segments: [DepthBar.Segment]
    var drain: DepthBar.Drain?
    var isLow = false
    /// The System Data legend item opens what it's made of.
    var systemData: (() -> Void)?
    /// Hover text for the land band where it means something else
    /// ("Not in folders" on another drive).
    var systemNote: String?
    /// Direct destination navigation when a user clicks a bar band or legend item.
    var onSelectCategory: ((DepthBar.Category) -> Void)?

    @State private var focusedCategory: DepthBar.Category?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .lastTextBaseline, spacing: Theme.Space.gap) {
                    volume
                    Spacer(minLength: Theme.Space.gap)
                    hero(alignment: .trailing)
                }
                VStack(alignment: .leading, spacing: 8) {
                    volume
                    hero(alignment: .leading)
                }
            }

            if let free {
                DepthBar(
                    segments: segments,
                    free: free,
                    total: total,
                    drain: drain,
                    height: 24,
                    focusedCategory: $focusedCategory,
                    onSelect: handleSelect
                )
                FlowLayout(spacing: 12, lineSpacing: 6) {
                    ForEach(segments) { segment in
                        LegendItem(
                            segment: segment,
                            isFocused: focusedCategory == segment.category,
                            info: action(for: segment.category),
                            note: segment.category == .system ? systemNote : nil,
                            onHoverChanged: { hovering in
                                let next: DepthBar.Category? = hovering ? segment.category : (focusedCategory == segment.category ? nil : focusedCategory)
                                if next != focusedCategory {
                                    Motion.with(Motion.feedback) { focusedCategory = next }
                                }
                            }
                        )
                    }
                }
                .font(.callout)
            }
        }
    }

    private func handleSelect(_ category: DepthBar.Category) {
        if category == .system, let systemData {
            systemData()
            return
        }
        onSelectCategory?(category)
    }

    private func action(for category: DepthBar.Category) -> (() -> Void)? {
        if category == .system, let systemData { return systemData }
        guard let onSelectCategory else { return nil }
        switch category {
        case .applications, .yourFiles, .caches, .build, .trash:
            return { onSelectCategory(category) }
        case .system, .other, .free:
            return nil
        }
    }

    private var activeReadout: String? {
        guard let focusedCategory else { return nil }
        let bytes: Int64
        let label: String
        if focusedCategory == .free, let free {
            bytes = max(free, 0)
            label = DepthBar.Category.free.title
        } else if let seg = segments.first(where: { $0.category == focusedCategory }) {
            bytes = seg.bytes
            label = seg.name
        } else {
            return nil
        }
        let pct = total > 0 ? Int((Double(bytes) / Double(total) * 100).rounded()) : 0
        let hint = destinationHint(for: focusedCategory)
        if let hint {
            return "\(label) · \(bytes.bytes) (\(pct)%) · \(hint)"
        }
        return "\(label) · \(bytes.bytes) (\(pct)% of disk)"
    }

    private func destinationHint(for category: DepthBar.Category) -> String? {
        if category == .system && systemData != nil { return "Click to inspect" }
        guard onSelectCategory != nil else { return nil }
        switch category {
        case .applications: return "Click to open in Explorer"
        case .yourFiles: return "Click to open Home in Explorer"
        case .caches: return "Click to browse Caches"
        case .build: return "Click to browse Build files"
        case .trash: return "Click to open Trash in Explorer"
        case .system, .other, .free: return nil
        }
    }

    private var volume: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(name)
                .font(.title2.weight(.semibold))
                .lineLimit(1)
            Text(activeReadout ?? detail)
                .foregroundStyle(activeReadout != nil ? AnyShapeStyle(Theme.sea) : AnyShapeStyle(.secondary))
                .monospacedDigit()
                .lineLimit(1)
                .contentTransition(.opacity)
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private func hero(alignment: HorizontalAlignment) -> some View {
        if let free {
            VStack(alignment: alignment, spacing: 1) {
                Sounding(bytes: free, font: Theme.hero(40),
                         style: isLow ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                HStack(spacing: 4) {
                    if isLow {
                        Image(systemName: "exclamationmark.triangle.fill").accessibilityHidden(true)
                    }
                    Text(isLow ? "available · running low" : "available")
                }
                .font(.callout)
                .foregroundStyle(isLow ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.secondary))
            }
            .fixedSize()
            .accessibilityElement(children: .combine)
        }
    }
}

/// One band in the legend: its swatch, name, and upright tabular size, kept
/// whole when wrapping. Synchronizes hover state with `DepthBar` and acts as
/// a crisp interactive destination button when wired.
struct LegendItem: View {
    let segment: DepthBar.Segment
    var isFocused = false
    var info: (() -> Void)?
    var note: String?
    var onHoverChanged: ((Bool) -> Void)?

    var body: some View {
        Group {
            if let info {
                Button(action: info) {
                    HStack(spacing: 5) {
                        content
                        if segment.category == .system {
                            Image(systemName: "info.circle")
                                .font(.caption)
                                .foregroundStyle(Theme.sea)
                        }
                    }
                    .padding(.horizontal, 6)
                    .padding(.vertical, 3)
                    .background(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(isFocused ? Theme.sea.opacity(0.12) : .clear)
                    )
                }
                .buttonStyle(.plain)
                .help(helpText)
                .accessibilityHint(segment.category == .system ? "Shows what System Data is made of" : "Opens \(segment.name)")
            } else {
                content
                    .padding(.horizontal, 6)
                    .padding(.vertical, 3)
                    .background(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(isFocused ? Theme.sea.opacity(0.10) : .clear)
                    )
                    .help(helpText)
            }
        }
        .onHover { onHoverChanged?($0) }
    }

    private var helpText: String {
        if segment.category == .system && info != nil {
            return "See what System Data is made of"
        }
        return note ?? segment.category.help(bytes: segment.bytes, name: segment.name)
    }

    private var content: some View {
        HStack(spacing: 6) {
            DepthSwatch(category: segment.category)
                .frame(width: 10, height: 10)
            Text(segment.name)
                .fontWeight(isFocused ? .medium : .regular)
            Sounding(bytes: segment.bytes, font: Theme.soundingSmall, style: AnyShapeStyle(.secondary))
        }
        .lineLimit(1)
        .fixedSize()
        .accessibilityElement(children: .combine)
    }
}

/// The quiet contour field behind an Overview's header: very low contrast,
/// faded out before the lists start.
struct HeaderContours: View {
    var body: some View {
        ContourField(lines: 5)
            .padding(.horizontal, -Theme.Space.pageX)
            .padding(.top, -Theme.Space.section)
            .mask(LinearGradient(colors: [.black, .black.opacity(0.55), .clear], startPoint: .top, endPoint: .bottom))
            .opacity(0.75)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

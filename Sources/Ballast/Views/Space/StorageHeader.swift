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

/// What a disk has free and what fills it: the figure, the list of what's
/// on it, and the disk itself as a block you can turn. The list and the
/// block share one hover; clicking either goes there.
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
    /// The System Data row opens what it's made of.
    var systemData: (() -> Void)?
    /// Hover text for the system row where it means something else
    /// ("Not in folders" on another drive).
    var systemNote: String?
    /// Goes to a category when its row or block is clicked.
    var onSelectCategory: ((DepthBar.Category) -> Void)?
    /// False raises the block's pieces once as the header appears.
    var risen = true

    @State private var focusedCategory: DepthBar.Category?

    var body: some View {
        if let free {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .center, spacing: Theme.Space.section) {
                    VStack(alignment: .leading, spacing: 22) {
                        figure(free, size: 104)
                        legend.frame(width: 290)
                    }
                    .fixedSize(horizontal: true, vertical: false)
                    block(free).frame(minWidth: 330, maxWidth: .infinity).frame(height: 380)
                }
                VStack(alignment: .leading, spacing: 14) {
                    figure(free, size: 76)
                    block(free).frame(height: 250)
                    legend
                }
            }
        } else {
            VStack(alignment: .leading, spacing: 3) {
                Text(name).font(.title2.weight(.semibold)).lineLimit(1)
                Text(detail).foregroundStyle(.secondary).monospacedDigit().lineLimit(1)
            }
            .accessibilityElement(children: .combine)
        }
    }

    private func figure(_ free: Int64, size: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Sounding(bytes: free, font: Theme.hero(size), style: isLow ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
                .tracking(-size * 0.02)
                .lineLimit(1)
            HStack(spacing: 6) {
                if isLow { Image(systemName: "exclamationmark.triangle.fill").accessibilityHidden(true) }
                Text(isLow ? "free on \(name), running low" : "free on \(name)")
            }
            .font(.title3.weight(.medium))
            .foregroundStyle(isLow ? AnyShapeStyle(Theme.hazard) : AnyShapeStyle(.primary))
            .lineLimit(1)
            Text(detail)
                .foregroundStyle(.secondary)
                .monospacedDigit()
                .lineLimit(1)
                .padding(.top, 2)
        }
        .accessibilityElement(children: .combine)
    }

    private func block(_ free: Int64) -> some View {
        DiskBlock(segments: segments, free: free, drain: drain, focusedCategory: $focusedCategory, risen: risen) { category in
            action(for: category)?()
        }
    }

    private var legend: some View {
        VStack(spacing: 0) {
            ForEach(segments) { segment in
                LegendRow(segment: segment, isFocused: focusedCategory == segment.category, open: action(for: segment.category),
                          note: segment.category == .system ? systemNote : nil) { hovering in
                    if hovering { focusedCategory = segment.category }
                    else if focusedCategory == segment.category { focusedCategory = nil }
                }
            }
        }
        .padding(.horizontal, -LegendRow.inset)
    }

    private func action(for category: DepthBar.Category) -> (() -> Void)? {
        if category == .system, let systemData { return systemData }
        guard let onSelectCategory else { return nil }
        switch category {
        case .applications, .yourFiles, .caches, .build, .trash: return { onSelectCategory(category) }
        case .system, .other, .free: return nil
        }
    }
}

/// One thing on the disk: its color, name and size.
private struct LegendRow: View {
    let segment: DepthBar.Segment
    let isFocused: Bool
    let open: (() -> Void)?
    let note: String?
    let hover: (Bool) -> Void

    static let inset: CGFloat = 8

    var body: some View {
        Group {
            if let open {
                Button(action: open) { content }.buttonStyle(.plain)
                    .accessibilityHint(segment.category == .system ? "Shows what System Data is made of" : "Opens \(segment.name)")
            } else {
                content
            }
        }
        .help(note ?? segment.category.help(bytes: segment.bytes, name: segment.name))
        .onHover(perform: hover)
    }

    private var content: some View {
        HStack(spacing: 10) {
            DepthSwatch(category: segment.category, corner: 2).frame(width: 12, height: 12)
            Text(segment.name)
            Spacer(minLength: 12)
            Sounding(bytes: segment.bytes, font: Theme.sounding)
        }
        .lineLimit(1)
        .padding(.horizontal, Self.inset)
        .frame(height: 30)
        .background(isFocused ? Theme.shoal : .clear, in: .rect(cornerRadius: Theme.Radius.row))
        .contentShape(.rect)
        .accessibilityElement(children: .combine)
    }
}

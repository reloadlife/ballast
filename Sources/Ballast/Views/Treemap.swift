import SwiftUI

/// Squarified treemap (Bruls, Huizing & van Wijk): lays tiles out in rows
/// whose aspect ratios stay close to 1, so small folders remain clickable.
enum TreemapLayout {
    static func layout(_ values: [Double], in rect: CGRect) -> [CGRect] {
        var result = [CGRect](repeating: .zero, count: values.count)
        let sum = values.reduce(0, +)
        guard sum > 0, rect.width > 0, rect.height > 0 else { return result }

        let areas = values.map { $0 * rect.width * rect.height / sum }
        var remaining = rect
        var start = 0
        while start < areas.count {
            let side = min(remaining.width, remaining.height)
            var end = start + 1
            var best = worstRatio(areas[start..<end], side: side)
            while end < areas.count {
                let next = worstRatio(areas[start...end], side: side)
                if next > best { break }
                best = next
                end += 1
            }

            let rowArea = areas[start..<end].reduce(0, +)
            let thickness = rowArea / side
            let vertical = remaining.width >= remaining.height  // row becomes a column on the left
            var offset: CGFloat = 0
            for i in start..<end {
                let length = areas[i] / thickness
                result[i] = vertical
                    ? CGRect(x: remaining.minX, y: remaining.minY + offset, width: thickness, height: length)
                    : CGRect(x: remaining.minX + offset, y: remaining.minY, width: length, height: thickness)
                offset += length
            }
            remaining = vertical
                ? CGRect(x: remaining.minX + thickness, y: remaining.minY, width: remaining.width - thickness, height: remaining.height)
                : CGRect(x: remaining.minX, y: remaining.minY + thickness, width: remaining.width, height: remaining.height - thickness)
            start = end
        }
        return result
    }

    private static func worstRatio(_ row: ArraySlice<Double>, side: Double) -> Double {
        let sum = row.reduce(0, +)
        guard let largest = row.max(), let smallest = row.min(), smallest > 0 else { return .infinity }
        return max(side * side * largest / (sum * sum), sum * sum / (side * side * smallest))
    }
}

/// One tile of the map.
struct TreemapTile: Identifiable, Hashable {
    /// `file` is a large file shown on its own; `files` is the rest of
    /// the folder's loose files; `rest` folds the smallest folders.
    enum Kind: Hashable { case folder, file, rest, files }
    /// The same id as the Explorer row it stands for, so selection matches.
    let id: String
    let dirID: Int64?
    let name: String
    let bytes: Int64
    let locked: Bool
    let planned: Bool
    let kind: Kind
    var newest: Int64 = 0
    /// Display path of a `file` tile.
    var filePath: String?
    /// macOS's own folders, which can't be moved: drawn as land.
    var land = false
}

enum TreemapColoring: String, CaseIterable, Identifiable {
    case size = "Size"
    case age = "Age"
    var id: Self { self }

    var help: String {
        switch self {
        case .size: "Deeper tiles weigh more"
        case .age: "Deeper tiles have been untouched longer"
        }
    }
}

/// A treemap in low relief, drawn in a single Canvas with contrast-verified depth-band
/// labels, crisp 2pt gutters, bidirectional hover/selection with the table,
/// an unobstructed status/legend strip below the map, and single-click select
/// + double-click open ergonomics.
struct TreemapCanvas: View {
    let tiles: [TreemapTile]
    var coloring: TreemapColoring = .size
    /// The tile whose Explorer row is selected.
    var selectedID: String?
    /// Optional bidirectional hover identity shared with the Explorer table.
    var hoveredID: Binding<String?>?
    /// Single-click selection handler; if nil, single-click invokes `onOpen`.
    var onSelect: ((TreemapTile) -> Void)?
    let onOpen: (TreemapTile) -> Void

    /// The tiles and the rectangles laid out for them, kept together so a
    /// draw never pairs new tiles with an old layout.
    struct Layout: Equatable {
        var tiles: [TreemapTile] = []
        var rects: [CGRect] = []
        var size: CGSize = .zero
        /// Bytes of the heaviest folder or file tile.
        var largest: Double = 1
        /// Total bytes represented across all laid-out tiles.
        var totalBytes: Int64 = 0

        init() {}

        init(tiles: [TreemapTile], size: CGSize) {
            self.tiles = tiles
            self.size = size
            rects = TreemapLayout.layout(tiles.map { Double($0.bytes) }, in: CGRect(origin: .zero, size: size))
            largest = Double(tiles.filter { $0.kind == .folder || $0.kind == .file }.map(\.bytes).max() ?? 1)
            totalBytes = tiles.reduce(0) { $0 + $1.bytes }
        }

        func index(at point: CGPoint) -> Int? {
            rects.firstIndex { $0.contains(point) }
        }
    }

    @State private var layout = Layout()
    @State private var localHoveredID: String?
    @State private var lastTap: (id: String, date: Date)?
    @Environment(\.displayScale) private var displayScale

    /// `initialSize` lays the tiles out before the first geometry report:
    /// for snapshots, which render a single frame.
    init(tiles: [TreemapTile], coloring: TreemapColoring = .size, selectedID: String? = nil,
         hoveredID: Binding<String?>? = nil, initialSize: CGSize? = nil,
         onSelect: ((TreemapTile) -> Void)? = nil, onOpen: @escaping (TreemapTile) -> Void) {
        self.tiles = tiles
        self.coloring = coloring
        self.selectedID = selectedID
        self.hoveredID = hoveredID
        self.onSelect = onSelect
        self.onOpen = onOpen
        _layout = State(initialValue: initialSize.map { Layout(tiles: tiles, size: $0) } ?? Layout())
    }

    private var activeHoverID: String? {
        hoveredID?.wrappedValue ?? localHoveredID
    }

    private var hoveredTile: TreemapTile? {
        guard let id = activeHoverID else { return nil }
        return layout.tiles.first { $0.id == id }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Canvas { context, size in
                let current = layout.size == size && layout.tiles == tiles ? layout : Layout(tiles: tiles, size: size)
                draw(current, in: &context)
            }
            .background {
                GeometryReader { proxy in
                    Color.clear
                        .onAppear { resize(to: proxy.size) }
                        .onChange(of: proxy.size) { _, size in resize(to: size) }
                }
            }
            .onChange(of: tiles) {
                layout = Layout(tiles: tiles, size: layout.size)
                setHover(nil)
            }
            .onContinuousHover { phase in
                let nextID: String?
                switch phase {
                case .active(let point):
                    if let index = layout.index(at: point), layout.tiles.indices.contains(index) {
                        nextID = layout.tiles[index].id
                    } else {
                        nextID = nil
                    }
                case .ended:
                    nextID = nil
                }
                setHover(nextID)
            }
            .gesture(SpatialTapGesture().onEnded { value in
                guard let index = layout.index(at: value.location), layout.tiles.indices.contains(index) else { return }
                handleTap(on: layout.tiles[index])
            })
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Folder map")
            .accessibilityValue(tiles.prefix(5).map { "\($0.name) \($0.bytes.bytes)" }.joined(separator: ", "))
            .accessibilityHint("The folder list below has the same items")

            // Always reserve the fixed 18 pt footer height so hovering a tile
            // never shrinks the canvas and triggers a resize/hover-clear loop.
            mapFooter
        }
        .animation(Motion.animation(Motion.feedback), value: activeHoverID)
    }

    private func setHover(_ id: String?) {
        if let hoveredID {
            if hoveredID.wrappedValue != id { hoveredID.wrappedValue = id }
        } else if localHoveredID != id {
            localHoveredID = id
        }
    }

    private func handleTap(on tile: TreemapTile) {
        guard let onSelect else {
            onOpen(tile)
            return
        }
        let now = Date.now
        if let lastTap, lastTap.id == tile.id, now.timeIntervalSince(lastTap.date) < 0.38 {
            self.lastTap = nil
            onOpen(tile)
        } else {
            lastTap = (tile.id, now)
            onSelect(tile)
        }
    }

    private func resize(to size: CGSize) {
        guard size != layout.size else { return }
        layout = Layout(tiles: tiles, size: size)
        setHover(nil)
    }

    // MARK: Map footer (unobstructed hover readout & Age legend)

    private var mapFooter: some View {
        HStack(spacing: 12) {
            if let tile = hoveredTile {
                HStack(spacing: 8) {
                    Text(tile.name)
                        .font(.callout.weight(.medium))
                        .lineLimit(1)
                        .truncationMode(.middle)
                    if tile.locked {
                        Text("Locked")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    } else {
                        Sounding(bytes: tile.bytes, font: Theme.soundingSmall, style: AnyShapeStyle(.secondary))
                        if layout.totalBytes > 0 {
                            let pct = Int((Double(tile.bytes) / Double(layout.totalBytes) * 100).rounded())
                            Text("(\(pct)%)")
                                .font(.caption)
                                .monospacedDigit()
                                .foregroundStyle(.tertiary)
                        }
                    }
                    if coloring == .age, tile.newest > 0 {
                        Text("· \(Age.relative(tile.newest))")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer(minLength: 8)
                if onSelect != nil, tile.dirID != nil {
                    Text("Double-click to open")
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                }
            } else if coloring == .age {
                AgeModeLegend()
            } else {
                Text(onSelect != nil ? "Click a tile to select · Double-click to open" : "Click a tile to open")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
        }
        .padding(.horizontal, 4)
        .frame(height: 18)
        .accessibilityHidden(true)
    }

    // MARK: Drawing

    private func draw(_ layout: Layout, in context: inout GraphicsContext) {
        let hairline = 1 / max(displayScale, 1)
        let hoverID = activeHoverID
        for (index, tile) in layout.tiles.enumerated() where index < layout.rects.count {
            // Crisp 2 pt total gutter between adjacent tiles.
            let box = layout.rects[index].insetBy(dx: 1, dy: 1)
            guard box.width > 1, box.height > 1 else { continue }
            let radius = min(Theme.Radius.tile, min(box.width, box.height) / 3)
            let style = Self.style(for: tile, coloring: coloring, largest: layout.largest)
            // Seen from above and a little in front: a heavier tile stands
            // taller, so more of its front shows. The one under the pointer
            // rises. The tile keeps its true area, front included.
            let tall = style.outlined ? 0 : 3 + 7 * sqrt(min(Double(tile.bytes) / max(layout.largest, 1), 1))
            let front = min(tall + (tile.id == hoverID && !style.outlined ? 3 : 0), box.height / 4)
            let whole = Path(roundedRect: box, cornerRadius: radius)
            context.fill(whole, with: .color(style.fill))
            if front > 0 { context.fill(whole, with: .color(.black.opacity(0.42))) }
            let rect = CGRect(x: box.minX, y: box.minY, width: box.width, height: box.height - front)
            let shape = Path(roundedRect: rect, cornerRadius: radius)
            context.fill(shape, with: .color(style.fill))
            if style.outlined {
                context.stroke(shape, with: .color(Theme.contour),
                               style: StrokeStyle(lineWidth: hairline, dash: style.dashed ? [3, 2] : []))
            }
            let inner = Path(roundedRect: rect.insetBy(dx: 1.5, dy: 1.5), cornerRadius: max(radius - 1.5, 0),
                             style: .continuous)
            if tile.id == selectedID {
                context.stroke(inner, with: .color(style.label), lineWidth: 2)
            } else if tile.id == hoverID {
                context.stroke(shape, with: .color(style.label.opacity(0.75)), lineWidth: 1.5)
            }
            // Adaptive label fitting without overlapping borders.
            if rect.width > 64, rect.height > 26 {
                let name = Text(tile.name)
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(style.label)
                context.draw(name, in: CGRect(x: rect.minX + 8, y: rect.minY + 6, width: rect.width - 16, height: 17))
                if rect.height > 46, rect.width > 72 {
                    let size = Text(tile.locked ? "Locked" : tile.bytes.bytes)
                        .font(Theme.soundingSmall)
                        .foregroundStyle(style.label)
                    context.draw(size, in: CGRect(x: rect.minX + 8, y: rect.minY + 24, width: rect.width - 16, height: 17))
                }
            }
        }
    }

    struct TileStyle {
        let fill: Color
        let label: Color
        /// Aggregates, locked folders, and unknown-age tiles get a contour line.
        let outlined: Bool
        var dashed = false
    }

    /// Depth bands by weight relative to the heaviest tile (or discrete age
    /// buckets), land for macOS's own folders, shoal for aggregates/locked/unknown.
    /// Every foreground/background pair uses explicit contrast-verified colors.
    static func style(for tile: TreemapTile, coloring: TreemapColoring, largest: Double, now: Date = .now) -> TileStyle {
        // Gathered to clean: orange, as everywhere.
        if tile.planned { return TileStyle(fill: Theme.accent, label: Theme.onAccent, outlined: false) }
        if tile.locked || tile.kind == .rest || tile.kind == .files {
            return TileStyle(fill: Theme.shoal, label: .secondary, outlined: true, dashed: tile.locked)
        }
        if tile.land {
            return TileStyle(fill: Theme.land, label: Theme.landLabel, outlined: false)
        }
        if coloring == .age, tile.newest <= 0 {
            return TileStyle(fill: Theme.shoal, label: .secondary, outlined: true, dashed: true)
        }
        let band = band(for: level(of: tile, coloring: coloring, largest: largest, now: now))
        return TileStyle(fill: Theme.depth[band], label: Theme.dataLabel(forBand: band), outlined: false)
    }

    /// 0...1: the square root of the share of the heaviest tile in Size mode,
    /// or discrete age buckets in Age mode (<=7d, 8–30d, 31–90d, 91–365d, >1 yr).
    static func level(of tile: TreemapTile, coloring: TreemapColoring, largest: Double, now: Date = .now) -> Double {
        switch coloring {
        case .size:
            return sqrt(min(max(Double(tile.bytes) / max(largest, 1), 0), 1))
        case .age:
            guard tile.newest > 0 else { return 0 }
            let days = max(now.timeIntervalSince1970 - Double(tile.newest), 0) / 86_400
            switch days {
            case ..<8: return 0.0
            case ..<31: return 0.25
            case ..<91: return 0.50
            case ..<366: return 0.75
            default: return 1.0
            }
        }
    }

    /// The band `Theme.depth(_:)` picks for a level.
    static func band(for level: Double) -> Int {
        let last = Theme.depth.count - 1
        return min(max(Int((min(max(level, 0), 1) * Double(last)).rounded()), 0), last)
    }
}

/// Explicit discrete legend shown beneath the treemap in Age coloring mode.
struct AgeModeLegend: View {
    private static let buckets: [(band: Int, label: String)] = [
        (0, "≤ 7d"),
        (1, "8–30d"),
        (2, "31–90d"),
        (3, "91–365d"),
        (4, "> 1 yr"),
    ]

    var body: some View {
        HStack(spacing: 10) {
            Text("Last modified")
                .font(.caption.weight(.medium))
                .foregroundStyle(.secondary)
            ForEach(Self.buckets, id: \.band) { bucket in
                HStack(spacing: 4) {
                    RoundedRectangle(cornerRadius: 2.5, style: .continuous)
                        .fill(Theme.depth[bucket.band])
                        .frame(width: 9, height: 9)
                    Text(bucket.label)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            HStack(spacing: 4) {
                RoundedRectangle(cornerRadius: 2.5, style: .continuous)
                    .fill(Theme.shoal)
                    .overlay {
                        RoundedRectangle(cornerRadius: 2.5, style: .continuous)
                            .strokeBorder(Theme.contour, style: StrokeStyle(lineWidth: 1, dash: [2, 1.5]))
                    }
                    .frame(width: 9, height: 9)
                Text("Unknown")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }
}

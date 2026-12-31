import SwiftUI

/// The disk as one solid object: a deck the size of the whole disk, with a
/// block standing on it for everything it holds. Every block is equally
/// tall, so its footprint and its volume are both its true share, and the
/// bare deck is the free space. What can be cleaned is orange and floats a
/// little off the deck, ready to lift.
///
/// Drag to turn it. Hovering a block lifts it and names it in the list
/// beside it. When a cleanup moves or frees space (`drain`), a piece that
/// size lifts away. Nothing moves on its own, so it costs nothing at rest.
struct DiskBlock: View {
    let segments: [DepthBar.Segment]
    let free: Int64
    var drain: DepthBar.Drain?
    var focusedCategory: Binding<DepthBar.Category?>?
    var onSelect: ((DepthBar.Category) -> Void)?

    @State private var yaw = Self.restingYaw
    @State private var yawAtDragStart: Double?
    /// The piece leaving, 0 (in place) to 1 (gone).
    @State private var departure = 0.0
    @State private var isRisen: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var colorScheme

    nonisolated static let restingYaw = -0.62

    /// `risen: false` lets the blocks come up out of the deck once, when
    /// the view appears; snapshots start with them standing.
    init(segments: [DepthBar.Segment], free: Int64, drain: DepthBar.Drain? = nil,
         focusedCategory: Binding<DepthBar.Category?>? = nil, risen: Bool = true,
         onSelect: ((DepthBar.Category) -> Void)? = nil) {
        self.segments = segments
        self.free = free
        self.drain = drain
        self.focusedCategory = focusedCategory
        self.onSelect = onSelect
        _isRisen = State(initialValue: risen)
    }

    private var lifts: [Double] {
        DepthBar.Category.allCases.map { focusedCategory?.wrappedValue == $0 && $0 != .free ? 1 : 0 }
    }

    var body: some View {
        GeometryReader { geo in
            let scene = BlockScene(bytes: BlockLayout.bytes(segments, free: free), lifts: lifts, yaw: yaw,
                                   rise: isRisen ? 1 : 0)
            BlockCanvas(scene: scene, departure: departure, drain: drain,
                        total: segments.reduce(max(free, 0)) { $0 + $1.bytes }, isDark: colorScheme == .dark)
                .contentShape(.rect)
                .onContinuousHover { phase in
                    switch phase {
                    case .active(let point): focus(scene.category(at: point, in: geo.size))
                    case .ended: focus(nil)
                    }
                }
                .gesture(turning)
                .simultaneousGesture(SpatialTapGesture().onEnded { tap in
                    if let category = scene.category(at: tap.location, in: geo.size) { onSelect?(category) }
                })
        }
        .pointerStyle(.grabIdle)
        .onAppear {
            guard !isRisen else { return }
            withAnimation(reduceMotion ? nil : .spring(duration: 0.9, bounce: 0.12)) { isRisen = true }
        }
        .onChange(of: drain?.token) { _, token in
            guard token != nil, !reduceMotion else { return }
            departure = 0
            withAnimation(.easeIn(duration: Motion.dropDuration)) { departure = 1 } completion: { departure = 0 }
        }
        .animation(Motion.animation(Motion.figure), value: segments.map(\.bytes))
        .animation(Motion.animation(Motion.layout), value: focusedCategory?.wrappedValue)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Storage")
        .accessibilityValue(DepthBar.summary(segments, free: free))
    }

    private var turning: some Gesture {
        DragGesture(minimumDistance: 4)
            .onChanged { drag in
                let start = yawAtDragStart ?? yaw
                yawAtDragStart = start
                yaw = start - drag.translation.width * 0.008
            }
            .onEnded { drag in
                let start = yawAtDragStart ?? yaw
                yawAtDragStart = nil
                withAnimation(Motion.animation(.spring(duration: 0.8, bounce: 0))) {
                    yaw = start - drag.predictedEndTranslation.width * 0.008
                }
            }
    }

    private func focus(_ category: DepthBar.Category?) {
        guard let focusedCategory, focusedCategory.wrappedValue != category else { return }
        focusedCategory.wrappedValue = category
    }
}

/// The numbers SwiftUI animates in the scene, as one vector.
struct BlockVector: VectorArithmetic {
    var values: [Double]

    static var zero: BlockVector { BlockVector(values: []) }
    static func + (a: Self, b: Self) -> Self { combine(a, b, +) }
    static func - (a: Self, b: Self) -> Self { combine(a, b, -) }
    mutating func scale(by factor: Double) { values = values.map { $0 * factor } }
    var magnitudeSquared: Double { values.reduce(0) { $0 + $1 * $1 } }

    private static func combine(_ a: Self, _ b: Self, _ op: (Double, Double) -> Double) -> Self {
        let count = max(a.values.count, b.values.count)
        return Self(values: (0..<count).map { op($0 < a.values.count ? a.values[$0] : 0, $0 < b.values.count ? b.values[$0] : 0) })
    }
}

/// Where each category stands on the deck, which is 1.3 wide and 1 deep.
enum BlockLayout {
    static let deck = CGRect(x: 0, y: 0, width: 1.3, height: 1)

    /// In the order of `Category.allCases`, as shares of the disk.
    static func bytes(_ segments: [DepthBar.Segment], free: Int64) -> [Double] {
        let all = DepthBar.Category.allCases.map { category in
            category == .free ? Double(max(free, 0))
                : segments.filter { $0.category == category }.reduce(0.0) { $0 + Double(max($1.bytes, 0)) }
        }
        let total = max(all.reduce(0, +), 1)
        return all.map { $0 / total }
    }

    /// Biggest first keeps footprints close to square; what waits in the
    /// Trash and the free deck always come last, side by side.
    static func rects(_ shares: [Double]) -> [DepthBar.Category: CGRect] {
        let last: [DepthBar.Category] = [.trash, .free]
        let shown = zip(DepthBar.Category.allCases, shares).filter { $0.1 > 0.0005 }
        let ordered = shown.filter { !last.contains($0.0) }.sorted { $0.1 > $1.1 } + shown.filter { last.contains($0.0) }
        let rects = TreemapLayout.layout(ordered.map(\.1), in: deck)
        return Dictionary(uniqueKeysWithValues: zip(ordered.map(\.0), rects))
    }
}

/// The scene's geometry for one frame: a turntable seen from above.
struct BlockScene: Equatable {
    var bytes: [Double]
    var lifts: [Double]
    var yaw: Double
    var rise: Double

    static let height = 0.3
    /// How far above the deck the camera looks from.
    static let pitch = 0.62
    static let gap = 0.011

    struct Block {
        let category: DepthBar.Category
        let rect: CGRect
        let base: Double
        let top: Double
    }

    var blocks: [Block] {
        BlockLayout.rects(bytes).compactMap { category, rect in
            guard category != .free else { return nil }
            let index = DepthBar.Category.allCases.firstIndex(of: category) ?? 0
            let lift = (lifts.indices.contains(index) ? lifts[index] : 0) * 0.11 + (category.isCleanable ? 0.035 : 0)
            let inset = min(Self.gap, rect.width / 3, rect.height / 3)
            return Block(category: category, rect: rect.insetBy(dx: inset, dy: inset), base: lift * rise,
                         top: (Self.height + lift) * rise)
        }
    }

    /// Farthest first.
    func sorted(_ blocks: [Block]) -> [Block] {
        var rest = blocks
        var result: [Block] = []
        while !rest.isEmpty {
            let index = rest.indices.first { i in rest.allSatisfy { !Self.canCover(rest[i].rect, $0.rect, yaw: yaw) } } ?? 0
            result.append(rest.remove(at: index))
        }
        return result
    }

    /// Whether `a` can hide part of `b`. Blocks never overlap on the deck,
    /// so a line runs between them: the one on the camera's side of it can
    /// cover the other. When lines along both edges separate them and
    /// disagree, neither can.
    static func canCover(_ a: CGRect, _ b: CGRect, yaw: Double) -> Bool {
        let e = 1e-6
        let (s, c) = (sin(yaw), cos(yaw))
        let nearer = (a.minX >= b.maxX - e && s > 0) || (a.maxX <= b.minX + e && s < 0)
            || (a.minY >= b.maxY - e && c > 0) || (a.maxY <= b.minY + e && c < 0)
        let farther = (a.minX >= b.maxX - e && s < 0) || (a.maxX <= b.minX + e && s > 0)
            || (a.minY >= b.maxY - e && c < 0) || (a.maxY <= b.minY + e && c > 0)
        return nearer && !farther
    }

    /// A point on the deck (z up) to a point in the view.
    func project(_ x: Double, _ y: Double, _ z: Double, in size: CGSize) -> CGPoint {
        let dx = x - BlockLayout.deck.midX, dy = y - BlockLayout.deck.midY
        let side = dx * cos(yaw) - dy * sin(yaw)
        let depth = dx * sin(yaw) + dy * cos(yaw)
        let near = 1 / (1 - 0.13 * depth)
        // The deck's diagonal and the raised blocks always fit.
        let scale = min(size.width / 1.78, size.height / 1.42)
        return CGPoint(x: size.width / 2 + side * near * scale,
                       y: size.height * 0.56 + (depth * sin(Self.pitch) - z * cos(Self.pitch)) * near * scale)
    }

    func top(_ rect: CGRect, z: Double, in size: CGSize) -> Path {
        polygon([(rect.minX, rect.minY, z), (rect.maxX, rect.minY, z), (rect.maxX, rect.maxY, z), (rect.minX, rect.maxY, z)], in: size)
    }

    /// The sides facing the camera, and how much light each gets (0...1).
    func sides(_ rect: CGRect, from base: Double, to top: Double, in size: CGSize) -> [(path: Path, light: Double)] {
        let corners = [(rect.minX, rect.minY), (rect.maxX, rect.minY), (rect.maxX, rect.maxY), (rect.minX, rect.maxY)]
        let normals = [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)]
        return (0..<4).compactMap { i in
            let (nx, ny) = normals[i]
            guard nx * sin(yaw) + ny * cos(yaw) > 0.02 else { return nil }
            let a = corners[i], b = corners[(i + 1) % 4]
            let path = polygon([(a.0, a.1, top), (b.0, b.1, top), (b.0, b.1, base), (a.0, a.1, base)], in: size)
            // The light stands to the left of the camera, wherever it turns.
            return (path, 0.5 - 0.5 * (nx * cos(yaw) - ny * sin(yaw)))
        }
    }

    func polygon(_ points: [(Double, Double, Double)], in size: CGSize) -> Path {
        var path = Path()
        path.addLines(points.map { project($0.0, $0.1, $0.2, in: size) })
        path.closeSubpath()
        return path
    }

    /// The block under a point, nearest first; the bare deck is free space.
    func category(at point: CGPoint, in size: CGSize) -> DepthBar.Category? {
        for block in sorted(blocks).reversed() {
            if top(block.rect, z: block.top, in: size).contains(point)
                || sides(block.rect, from: block.base, to: block.top, in: size).contains(where: { $0.path.contains(point) }) {
                return block.category
            }
        }
        return top(BlockLayout.deck, z: 0, in: size).contains(point) ? .free : nil
    }
}

private struct BlockCanvas: View, Animatable {
    var scene: BlockScene
    var departure: Double
    let drain: DepthBar.Drain?
    let total: Int64
    let isDark: Bool

    nonisolated var animatableData: BlockVector {
        get { BlockVector(values: scene.bytes + scene.lifts + [scene.yaw, scene.rise, departure]) }
        set {
            let n = DepthBar.Category.allCases.count
            guard newValue.values.count == n * 2 + 3 else { return }
            scene.bytes = Array(newValue.values[0..<n])
            scene.lifts = Array(newValue.values[n..<2 * n])
            scene.yaw = newValue.values[2 * n]
            scene.rise = newValue.values[2 * n + 1]
            departure = newValue.values[2 * n + 2]
        }
    }

    var body: some View {
        Canvas { context, full in
            // Room for the soft shadow outside the view's own bounds.
            let size = CGSize(width: full.width - 2 * Self.margin, height: full.height - 2 * Self.margin)
            context.translateBy(x: Self.margin, y: Self.margin)
            let deck = BlockLayout.deck.insetBy(dx: -0.03, dy: -0.03)
            // The deck's own shadow on the page.
            context.drawLayer { layer in
                layer.addFilter(.blur(radius: 22))
                layer.translateBy(x: 0, y: size.height * 0.07)
                layer.fill(scene.top(deck, z: -0.05, in: size), with: .color(.black.opacity(isDark ? 0.55 : 0.22)))
            }
            for side in scene.sides(deck, from: -0.045, to: 0, in: size) {
                context.fill(side.path, with: .color(Theme.shoal))
                context.fill(side.path, with: .color(.black.opacity(0.34 - 0.18 * side.light)))
            }
            let floor = scene.top(deck, z: 0, in: size)
            context.fill(floor, with: .color(Theme.shoal))
            context.stroke(floor, with: .color(Theme.contour), lineWidth: 1)

            let blocks = scene.sorted(scene.blocks)
            context.drawLayer { layer in
                layer.clip(to: floor)
                layer.addFilter(.blur(radius: 5))
                for block in blocks {
                    // Falls away from the light: right and toward the camera.
                    let reach = 0.05 + block.base * 0.9
                    let shadow = block.rect.offsetBy(dx: reach * (cos(scene.yaw) + sin(scene.yaw)),
                                                     dy: reach * (cos(scene.yaw) - sin(scene.yaw)))
                    layer.fill(scene.top(shadow, z: 0, in: size), with: .color(.black.opacity(isDark ? 0.5 : 0.2)))
                }
            }
            for block in blocks { draw(block, in: context, size: size) }
            drawDeparture(in: context, size: size)
        }
        .padding(-Self.margin)
    }

    private static let margin: CGFloat = 60

    private func draw(_ block: BlockScene.Block, in context: GraphicsContext, size: CGSize) {
        // The Trash's flat color is see-through; a block isn't.
        let color = block.category == .trash ? Theme.verdictBlocked : block.category.color
        for side in scene.sides(block.rect, from: block.base, to: block.top, in: size) {
            context.fill(side.path, with: .color(color))
            context.fill(side.path, with: .color(.black.opacity(0.46 - 0.3 * side.light)))
        }
        let top = scene.top(block.rect, z: block.top, in: size)
        context.fill(top, with: .color(color))
        if block.category == .trash {
            context.stroke(scene.top(block.rect.insetBy(dx: block.rect.width * 0.14, dy: block.rect.height * 0.14), z: block.top, in: size),
                           with: .color(.primary.opacity(0.5)), style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
        }
        // The lit edge that makes a matte face read as solid.
        context.stroke(top, with: .color(.white.opacity(isDark ? 0.22 : 0.3)), lineWidth: 0.75)
    }

    /// The piece that left, going up and out.
    private func drawDeparture(in context: GraphicsContext, size: CGSize) {
        guard let drain, departure > 0, departure < 1 else { return }
        let rects = BlockLayout.rects(scene.bytes)
        let home = rects[drain.from] ?? rects[.free] ?? BlockLayout.deck
        let area = Double(drain.bytes) / Double(max(total, 1)) * BlockLayout.deck.width * BlockLayout.deck.height
        let share = min(max(sqrt(area / max(home.width * home.height, 0.0001)), 0.2), 1)
        let rect = home.insetBy(dx: home.width * (1 - share) / 2, dy: home.height * (1 - share) / 2)
        var layer = context
        layer.opacity = 1 - departure
        let base = BlockScene.height + departure * 0.5
        draw(.init(category: drain.from, rect: rect, base: base, top: base + BlockScene.height * 0.5), in: layer, size: size)
    }
}

extension DepthBar.Category {
    /// What a cleanup can take off the disk.
    var isCleanable: Bool { self == .caches || self == .build }
}

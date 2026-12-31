import BallastCore
import Foundation
import Testing
@testable import Ballast

@Suite struct DiskBlockTests {
    private let segments: [DepthBar.Segment] = [
        .init(category: .applications, bytes: 92), .init(category: .yourFiles, bytes: 310), .init(category: .caches, bytes: 48),
        .init(category: .build, bytes: 71), .init(category: .system, bytes: 118), .init(category: .trash, bytes: 26),
    ]

    private func scene(yaw: Double) -> BlockScene {
        BlockScene(bytes: BlockLayout.bytes(segments, free: 73), lifts: DepthBar.Category.allCases.map { _ in 0 }, yaw: yaw, rise: 1)
    }

    @Test func footprintsAreTrueShares() throws {
        let rects = BlockLayout.rects(BlockLayout.bytes(segments, free: 73))
        let deck = BlockLayout.deck.width * BlockLayout.deck.height
        let total = Double(92 + 310 + 48 + 71 + 118 + 26 + 73)
        for segment in segments {
            let rect = try #require(rects[segment.category])
            #expect(abs(rect.width * rect.height / deck - Double(segment.bytes) / total) < 1e-9)
        }
        #expect(rects[.free] != nil, "the bare deck is the free space")
    }

    /// Whichever way it's turned, nothing drawn later is hidden by
    /// something drawn before it.
    @Test func drawsFarthestFirstFromEveryAngle() {
        for step in 0..<72 {
            let scene = scene(yaw: Double(step) * .pi / 36 + 0.01)
            let drawn = scene.sorted(scene.blocks)
            #expect(drawn.count == segments.count)
            for (i, early) in drawn.enumerated() {
                for late in drawn[(i + 1)...] {
                    #expect(!BlockScene.canCover(early.rect, late.rect, yaw: scene.yaw), "\(early.category) before \(late.category) at step \(step)")
                }
            }
        }
    }

    @Test func findsWhatIsUnderThePointer() throws {
        let size = CGSize(width: 480, height: 380)
        let scene = scene(yaw: DiskBlock.restingYaw)
        let block = try #require(scene.blocks.first { $0.category == .yourFiles })
        let point = scene.project(block.rect.midX, block.rect.midY, block.top, in: size)
        #expect(scene.category(at: point, in: size) == .yourFiles)
        #expect(scene.category(at: CGPoint(x: 1, y: 1), in: size) == nil)
    }

    @Test func accentLabelsAreReadable() {
        for isDark in [false, true] {
            #expect(contrast(ChartPalette.onAccentHex, on: ChartPalette.accentHex(isDark: isDark)) >= 5)
        }
    }
}

import AppKit
import BallastCore
import SwiftUI

/// Ballast's visual world, "Deck": the disk is a deck, what it holds stands
/// on it as solid blocks, and cleaning lifts blocks off. Ink and concrete
/// greys carry everything; five contrast-verified greys step with weight.
/// Orange means one thing: what can be cleaned, and the button that does
/// it. Red marks only hazards the user can act on. Every color comes from
/// `ChartPalette` in `BallastCore`, so the app, menu bar and widgets agree.
enum Theme {
    // MARK: Ground

    /// Open water: the content background.
    static var water: Color { ChartPalette.water }
    /// A step up from the water, for grouped surfaces that sit on it.
    static var shoal: Color { ChartPalette.shoal }
    /// The page list, a step below the water.
    static var sidebar: Color { ChartPalette.sidebar }
    /// Land: what can't be moved. Only the System segment and its legend.
    static var land: Color { ChartPalette.land }
    /// The hairline every contour and divider is drawn with.
    static var contour: Color { ChartPalette.contour }

    // MARK: Depth (data)

    /// Five depth bands, shallow to deep. Size, weight and emphasis step
    /// through these and nothing else. In a night chart deep water is the
    /// brightest band, so "heavier" always reads as "stronger".
    static var depth: [Color] { ChartPalette.depth }

    /// Data marks, selection outlines and share-bar fills (depth band 3).
    /// System controls take `control` instead.
    static var sea: Color { depth[3] }
    /// The fill selected system controls take (segmented selections,
    /// toggled buttons) in place of the system blue, tuned for white labels
    /// across day, night, and Increase Contrast.
    static var control: Color { ChartPalette.control }
    /// The one accent: what can be cleaned, and a page's primary action.
    static var accent: Color { ChartPalette.accent }
    static var accentSoft: Color { ChartPalette.accentSoft }
    static var accentText: Color { ChartPalette.accentText }
    static var onAccent: Color { ChartPalette.onAccent }
    /// The strongest neutral.
    static var ink: Color { depth[4] }
    /// Text and symbols that sit on an ink plate.
    static var onInk: Color { ChartPalette.onInk }

    /// Hazards the user can act on (low space, items that
    /// need a decision, findings needing attention). Never decoration.
    static var hazard: Color { ChartPalette.hazard }

    /// The fill of irreversible delete buttons. Darker than the system red,
    /// whose white labels only reach 3.5:1; this one gives them 5.7:1.
    static let destructive = Color(red: 0.769, green: 0.153, blue: 0.106)

    // MARK: Verdicts & labels

    /// Safety verdict colors. These are only the second cue: every verdict
    /// also has its own symbol shape (`SafetyMark`).
    static var verdictSafe: Color { ChartPalette.verdictSafe }
    static var verdictCaution: Color { ChartPalette.verdictCaution }
    static var verdictBlocked: Color { ChartPalette.verdictBlocked }

    /// Secondary path text tuned for crisp contrast on water and shoal.
    static var pathText: Color { ChartPalette.pathText }

    /// Explicit contrast-verified foreground color for text on a depth band.
    static func dataLabel(forBand band: Int) -> Color {
        ChartPalette.dataLabel(forBand: band)
    }

    /// Contrast-verified foreground color for text drawn on Land.
    static var landLabel: Color { ChartPalette.landLabel }

    /// A color for a value between 0 and 1 on the depth scale.
    static func depth(_ fraction: Double) -> Color {
        let clamped = min(max(fraction, 0), 1)
        let index = min(Int((clamped * Double(depth.count - 1)).rounded()), depth.count - 1)
        return depth[index]
    }

    // MARK: Type

    /// Soundings: upright SF Pro with tabular numerals so dense lists stay
    /// calm, readable, and aligned to one trailing column edge.
    static let sounding = Font.body.weight(.medium).monospacedDigit()
    static let soundingSmall = Font.callout.monospacedDigit()
    /// The one figure that owns a screen (free space on Home, a
    /// folder's size in Map, what cleaning frees on Cleanup).
    static func hero(_ size: CGFloat = 40) -> Font {
        .system(size: size, weight: .bold).width(.condensed).monospacedDigit()
    }

    // MARK: Shape

    enum Radius {
        static let bar: CGFloat = 3
        static let tile: CGFloat = 3
        static let row: CGFloat = 6
        static let card: CGFloat = 8
        static let panel: CGFloat = 12
    }

    enum Space {
        static let rowY: CGFloat = 9
        static let gap: CGFloat = 12
        static let inset: CGFloat = 16
        static let section: CGFloat = 26
        static let pageX: CGFloat = 32
        /// The widest one column of rows gets: past this a name and its
        /// figure are too far apart to read as one row.
        static let columnMax: CGFloat = 960
        /// From here a page puts its sections in two columns.
        static let twoColumns: CGFloat = 1060
        /// Two full columns and the space between.
        static let pageMax: CGFloat = columnMax * 2 + section
    }
}

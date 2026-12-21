import AppKit
import SwiftUI

/// Shared extension-safe chart colors for both the main app and widgets so
/// every surface (Overview, Menu Bar, Widget) speaks the exact same nautical
/// depth-band palette in light, dark, and Increase Contrast appearances.
public enum ChartPalette {
    public static let water = dynamic(light: 0xF7FAFB, dark: 0x0B1924, lightHC: 0xFFFFFF, darkHC: 0x050E16)
    public static let shoal = dynamic(light: 0xEDF4F7, dark: 0x142A39, lightHC: 0xE3EDF2, darkHC: 0x152F40)
    /// Pure, deterministic hex table for the five depth bands across all four
    /// appearances — single source of truth for live rendering and WCAG tests.
    public static func depthHex(band: Int, isDark: Bool, isHC: Bool) -> UInt32 {
        let clamped = min(max(band, 0), 4)
        let table: [(light: UInt32, dark: UInt32, lightHC: UInt32, darkHC: UInt32)] = [
            (0xD3E7F0, 0x1E4055, 0xB9D8E6, 0x1B3B50),
            (0xA2CBDD, 0x30637F, 0x8AC0D7, 0x214F6B),
            (0x66AAC6, 0x5299B7, 0x65B0CC, 0x79BEDC),
            (0x22668A, 0x71B8D4, 0x0F4666, 0xA6D5EE),
            (0x10344E, 0xA2D6E9, 0x072239, 0xDDF1FA),
        ]
        let row = table[clamped]
        switch (isDark, isHC) {
        case (true, true): return row.darkHC
        case (true, false): return row.dark
        case (false, true): return row.lightHC
        case (false, false): return row.light
        }
    }

    /// Pure, deterministic foreground hex for text drawn on a depth band.
    public static func dataLabelHex(forBand band: Int, isDark: Bool, isHC: Bool) -> UInt32 {
        let clamped = min(max(band, 0), 4)
        let useLight = isDark ? (clamped <= 1) : (clamped >= 3)
        if useLight {
            return isHC ? 0xFFFFFF : (isDark ? 0xF5FAFC : 0xFFFFFF)
        } else {
            return isHC ? 0x000000 : (isDark ? 0x071923 : 0x0A2130)
        }
    }

    public static func landHex(isDark: Bool, isHC: Bool) -> UInt32 {
        switch (isDark, isHC) {
        case (true, true): 0x55472D
        case (true, false): 0x544831
        case (false, true): 0xD8C796
        case (false, false): 0xE9DDBB
        }
    }

    public static func landLabelHex(isDark: Bool, isHC: Bool) -> UInt32 {
        if isDark {
            return isHC ? 0xFFFFFF : 0xF5FAFC
        } else {
            return isHC ? 0x000000 : 0x0A2130
        }
    }

    /// Five contrast-verified depth bands, shallow (0) to deep (4).
    /// Night chart inverts luminance so heavier always reads stronger.
    /// Every foreground/background pair passes WCAG AA (>= 5.0:1) in normal
    /// mode and WCAG AAA (>= 7.0:1) under Increase Contrast.
    public static let depthNSColors: [NSColor] = (0..<5).map { band in
        NSColor(name: nil) { appearance in
            let (isDark, isHC) = Self.appearanceFlags(appearance)
            return Self.nsColor(hex: Self.depthHex(band: band, isDark: isDark, isHC: isHC), alpha: 1)
        }
    }

    public static let depth: [Color] = depthNSColors.map(Color.init(nsColor:))

    public static let landNSColor = NSColor(name: nil) { appearance in
        let (isDark, isHC) = Self.appearanceFlags(appearance)
        return Self.nsColor(hex: Self.landHex(isDark: isDark, isHC: isHC), alpha: 1)
    }
    public static var land: Color { Color(nsColor: landNSColor) }

    public static let control = dynamic(light: 0x22668A, dark: 0x316D8F, lightHC: 0x164F71, darkHC: 0x1A5576)
    public static let onInk = dynamic(light: 0xF7FAFB, dark: 0x071923, lightHC: 0xFFFFFF, darkHC: 0x000000)
    public static let hazard = dynamic(light: 0xA31263, dark: 0xF77AB8, lightHC: 0x82094D, darkHC: 0xFFA4CE)

    public static let verdictSafe = dynamic(light: 0x176D50, dark: 0x64CDA4, lightHC: 0x10533A, darkHC: 0x82E4BA)
    public static let verdictCaution = dynamic(light: 0x8B5200, dark: 0xF4B967, lightHC: 0x693B00, darkHC: 0xFFCA72)
    public static let verdictBlocked = dynamic(light: 0x536675, dark: 0xA7BAC7, lightHC: 0x354D5C, darkHC: 0xC6D2DB)

    public static let pathText = dynamic(light: 0x516674, dark: 0xAFBFCA, lightHC: 0x354D5C, darkHC: 0xD1DEE5)
    public static let darkDataLabel = dynamic(light: 0x0A2130, dark: 0x071923, lightHC: 0x000000, darkHC: 0x000000)
    public static let lightDataLabel = dynamic(light: 0xFFFFFF, dark: 0xF5FAFC, lightHC: 0xFFFFFF, darkHC: 0xFFFFFF)

    public static let contour = dynamic(light: 0x2E6F93, dark: 0x6FB3D6, alpha: 0.18, darkAlpha: 0.20,
                                        hcAlpha: 0.40, darkHCAlpha: 0.45)

    /// Resolves dark mode and Increase Contrast reliably on macOS: checking
    /// `appearance.name` avoids `bestMatch(from:)` falling back to `.aqua`
    /// when a high-contrast appearance is active.
    private static func appearanceFlags(_ appearance: NSAppearance) -> (isDark: Bool, isHC: Bool) {
        let name = appearance.name
        let isHC = name == .accessibilityHighContrastAqua
            || name == .accessibilityHighContrastDarkAqua
            || name == .accessibilityHighContrastVibrantLight
            || name == .accessibilityHighContrastVibrantDark
        let isDark: Bool
        if name == .accessibilityHighContrastDarkAqua || name == .accessibilityHighContrastVibrantDark
            || name == .darkAqua || name == .vibrantDark {
            isDark = true
        } else if name == .accessibilityHighContrastAqua || name == .accessibilityHighContrastVibrantLight
            || name == .aqua || name == .vibrantLight {
            isDark = false
        } else {
            isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        }
        return (isDark, isHC)
    }

    /// Explicit contrast-verified foreground color for text drawn on a given
    /// depth band (0...4) across all four macOS appearances (>= 5.0:1 normal,
    /// >= 7.0:1 Increase Contrast).
    public static func dataLabelNSColor(forBand band: Int) -> NSColor {
        NSColor(name: nil) { appearance in
            let (isDark, isHC) = Self.appearanceFlags(appearance)
            return Self.nsColor(hex: Self.dataLabelHex(forBand: band, isDark: isDark, isHC: isHC), alpha: 1)
        }
    }

    public static func dataLabel(forBand band: Int) -> Color {
        Color(nsColor: dataLabelNSColor(forBand: band))
    }

    /// Contrast-verified foreground color for text drawn on Land (System Data).
    public static let landLabelNSColor = NSColor(name: nil) { appearance in
        let (isDark, isHC) = Self.appearanceFlags(appearance)
        return Self.nsColor(hex: Self.landLabelHex(isDark: isDark, isHC: isHC), alpha: 1)
    }

    public static var landLabel: Color { Color(nsColor: landLabelNSColor) }

    public static func dynamicNS(light: UInt32, dark: UInt32, lightHC: UInt32? = nil, darkHC: UInt32? = nil,
                                 alpha: CGFloat = 1, darkAlpha: CGFloat? = nil,
                                 hcAlpha: CGFloat? = nil, darkHCAlpha: CGFloat? = nil) -> NSColor {
        NSColor(name: nil) { appearance in
            let (isDark, isHC) = Self.appearanceFlags(appearance)
            let hex: UInt32
            let a: CGFloat
            switch (isDark, isHC) {
            case (true, true):
                hex = darkHC ?? dark; a = darkHCAlpha ?? hcAlpha ?? darkAlpha ?? alpha
            case (true, false):
                hex = dark; a = darkAlpha ?? alpha
            case (false, true):
                hex = lightHC ?? light; a = hcAlpha ?? alpha
            case (false, false):
                hex = light; a = alpha
            }
            return Self.nsColor(hex: hex, alpha: a)
        }
    }

    public static func dynamic(light: UInt32, dark: UInt32, lightHC: UInt32? = nil, darkHC: UInt32? = nil,
                               alpha: CGFloat = 1, darkAlpha: CGFloat? = nil,
                               hcAlpha: CGFloat? = nil, darkHCAlpha: CGFloat? = nil) -> Color {
        Color(nsColor: dynamicNS(light: light, dark: dark, lightHC: lightHC, darkHC: darkHC,
                                 alpha: alpha, darkAlpha: darkAlpha, hcAlpha: hcAlpha, darkHCAlpha: darkHCAlpha))
    }

    private static func nsColor(hex: UInt32, alpha: CGFloat) -> NSColor {
        NSColor(srgbRed: CGFloat((hex >> 16) & 0xFF) / 255,
                green: CGFloat((hex >> 8) & 0xFF) / 255,
                blue: CGFloat(hex & 0xFF) / 255, alpha: alpha)
    }
}

extension StatusSnapshot.Kind {
    /// The storage bar's category colors, shared by the Overview, the menu
    /// bar item and the widget so they can't drift apart.
    public var color: Color {
        switch self {
        case .applications: ChartPalette.depth[4]
        case .yourFiles: ChartPalette.depth[3]
        case .caches: ChartPalette.depth[2]
        case .buildFiles: ChartPalette.depth[1]
        case .system: ChartPalette.land
        }
    }
}

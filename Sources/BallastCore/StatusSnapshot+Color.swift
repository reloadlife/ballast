import AppKit
import SwiftUI

/// Shared extension-safe chart colors for both the main app and widgets so
/// every surface (the window, the menu bar, the widget) speaks the same
/// palette: deep green-black ink, concrete greys and one orange, in light, dark, and Increase Contrast appearances.
public enum ChartPalette {
    public static let water = dynamic(light: 0xE9ECEA, dark: 0x0E1517, lightHC: 0xFFFFFF, darkHC: 0x050809)
    public static let sidebar = dynamic(light: 0xDCE1DE, dark: 0x090F10, lightHC: 0xFFFFFF, darkHC: 0x000000)
    public static let shoal = dynamic(light: 0xF8F9F8, dark: 0x182123, lightHC: 0xEEF1EF, darkHC: 0x151E20)
    /// Pure, deterministic hex table for the five depth bands across all four
    /// appearances — single source of truth for live rendering and WCAG tests.
    public static func depthHex(band: Int, isDark: Bool, isHC: Bool) -> UInt32 {
        let clamped = min(max(band, 0), 4)
        let table: [(light: UInt32, dark: UInt32, lightHC: UInt32, darkHC: UInt32)] = [
            (0xD2D9D6, 0x263437, 0xC4CDC9, 0x23312F),
            (0xAAB7B4, 0x3B4E51, 0xA6B4B0, 0x33464A),
            (0x80928F, 0x7D9696, 0x95A6A2, 0x97AEAD),
            (0x415A5B, 0xA6BBB8, 0x2C4445, 0xC0D1CE),
            (0x182B2D, 0xDFE8E5, 0x0B1A1C, 0xF2F7F5),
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
            return isHC ? 0xFFFFFF : (isDark ? 0xF4F7F6 : 0xFFFFFF)
        } else {
            return isHC ? 0x000000 : (isDark ? 0x0A1112 : 0x0B1719)
        }
    }

    public static func landHex(isDark: Bool, isHC: Bool) -> UInt32 {
        switch (isDark, isHC) {
        case (true, true): 0x414644
        case (true, false): 0x474C4A
        case (false, true): 0xC6CBC7
        case (false, false): 0xBFC4C0
        }
    }

    public static func landLabelHex(isDark: Bool, isHC: Bool) -> UInt32 {
        if isDark {
            return isHC ? 0xFFFFFF : 0xF4F7F6
        } else {
            return isHC ? 0x000000 : 0x0B1719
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

    public static let control = dynamic(light: 0x2F4748, dark: 0x48615F, lightHC: 0x1E3334, darkHC: 0x3A5250)
    /// The one accent: what can be cleaned, and the button that does it.
    public static func accentHex(isDark: Bool) -> UInt32 { isDark ? 0xFF6B2C : 0xF4602A }
    /// Text on the accent.
    public static let onAccentHex: UInt32 = 0x150A04
    public static let accent = dynamic(light: accentHex(isDark: false), dark: accentHex(isDark: true))
    /// Its second step, for data only: build files beside caches.
    public static let accentSoft = dynamic(light: 0xF9A886, dark: 0xB94F22, lightHC: 0xD98058, darkHC: 0xD0683A)
    /// The accent as text or a symbol on the page.
    public static let accentText = dynamic(light: 0xA93A0B, dark: 0xFF8450, lightHC: 0x7F2800, darkHC: 0xFFA37C)
    public static let onAccent = dynamic(light: onAccentHex, dark: onAccentHex)
    public static let onInk = dynamic(light: 0xFFFFFF, dark: 0x0A1112, lightHC: 0xFFFFFF, darkHC: 0x000000)
    public static let hazard = dynamic(light: 0xB0162F, dark: 0xFF7088, lightHC: 0x8A0A20, darkHC: 0xFFB0B5)

    public static let verdictSafe = dynamic(light: 0x176D50, dark: 0x64CDA4, lightHC: 0x10533A, darkHC: 0x82E4BA)
    public static let verdictCaution = dynamic(light: 0x8B5200, dark: 0xF4B967, lightHC: 0x693B00, darkHC: 0xFFCA72)
    public static let verdictBlocked = dynamic(light: 0x556463, dark: 0xA9B8B6, lightHC: 0x384645, darkHC: 0xC9D4D2)

    public static let pathText = dynamic(light: 0x4F5F5E, dark: 0xB0BDBB, lightHC: 0x344241, darkHC: 0xD3DDDB)
    public static let darkDataLabel = dynamic(light: 0x0B1719, dark: 0x0A1112, lightHC: 0x000000, darkHC: 0x000000)
    public static let lightDataLabel = dynamic(light: 0xFFFFFF, dark: 0xF4F7F6, lightHC: 0xFFFFFF, darkHC: 0xFFFFFF)

    public static let contour = dynamic(light: 0x21383A, dark: 0xC4D6D3, alpha: 0.16, darkAlpha: 0.15,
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
        case .caches: ChartPalette.accent
        case .buildFiles: ChartPalette.accentSoft
        case .system: ChartPalette.land
        }
    }
}

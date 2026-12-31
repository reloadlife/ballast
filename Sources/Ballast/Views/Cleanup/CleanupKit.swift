import AppKit
import SwiftUI

// Small pieces the Clean Up page and Files share. Local variants of the
// shared kit where it didn't fit: a share bar without a GeometryReader per
// row, an age label without warning colors.

/// A divider drawn once, one device pixel high, in the contour color.
struct Hairline: View {
    var leading: CGFloat = 0

    var body: some View {
        ChartDivider(leading: leading)
    }
}

/// A row's share of its section's largest item, stepping through the
/// chart's depth bands by weight.
struct SuggestionShareBar: View {
    let fraction: Double
    var width: CGFloat = 60

    var body: some View {
        ShareBar(fraction: fraction, weight: fraction)
            .frame(width: width, height: 5)
    }
}

/// The byte column: every figure in a list ends on this trailing edge.
struct ByteColumn: View {
    let bytes: Int64
    var width: CGFloat = 86
    var font: Font = Theme.sounding
    var dimmed = false

    var body: some View {
        Sounding(bytes: bytes, font: font, style: dimmed ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary))
            .lineLimit(1)
            .frame(minWidth: width, alignment: .trailing)
    }
}

/// A row's figure when cleaning it may not give back its whole size: the
/// most it can be, and under it what's certain.
struct ReclaimColumn: View {
    let reclaim: Reclaim
    let onDisk: Int64
    var width: CGFloat = 86
    var font: Font = Theme.sounding
    var dimmed = false

    var body: some View {
        VStack(alignment: .trailing, spacing: 1) {
            if let bytes = reclaim.upTo {
                Sounding(bytes: bytes, font: font, style: dimmed ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary))
                    .lineLimit(1)
            } else {
                Text("Not known").font(.callout).foregroundStyle(.secondary)
            }
            if let note = reclaim.note(onDisk: onDisk) {
                Text(note)
                    .font(.caption)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .fixedSize()
            }
        }
        .frame(minWidth: width, alignment: .trailing)
        .help(reclaim.explanation ?? "")
        .accessibilityElement(children: .combine)
    }
}

/// A screen's figure for a total: what's certain, then what it could be.
struct ReclaimFigure: View {
    let reclaim: Reclaim
    var font: Font

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if !reclaim.isExact {
                Text(reclaim.atLeast == nil ? "up to" : "at least").font(.callout).foregroundStyle(.secondary)
            }
            Sounding(bytes: reclaim.atLeast ?? reclaim.most, font: font)
        }
        .accessibilityElement(children: .combine)
    }
}

/// "3 mo. ago": when something last changed, without warning colors
/// (age is information here, not a hazard).
struct AgeLabel: View {
    let newest: Int64

    var body: some View {
        Text(Age.relative(newest))
            .font(.subheadline)
            .monospacedDigit()
            .foregroundStyle(.secondary)
            .help(newest > 0 ? "Last changed \(Age.relative(newest))" : "When it last changed isn't known")
    }
}

/// The leading add control of a row in Files: adds it to what's gathered
/// in the dock, or takes it off again.
struct AddButton: View {
    /// Nil when it can't be cleaned.
    let added: Bool?
    /// What the button adds, for VoiceOver.
    let name: String
    let action: () -> Void

    var body: some View {
        Group {
            if let added {
                Button(action: action) {
                    Image(systemName: added ? "checkmark.circle.fill" : "plus.circle")
                        .font(.title3)
                        .foregroundStyle(added ? AnyShapeStyle(Theme.sea) : AnyShapeStyle(.secondary))
                        .contentTransition(.symbolEffect(.replace))
                }
                .buttonStyle(.borderless)
                .help(added ? "Take it off the Clean Up page" : "Add to Clean Up")
                .accessibilityLabel(added ? "Take \(name) off the Clean Up page" : "Add \(name) to Clean Up")
            } else {
                Color.clear
            }
        }
        .frame(width: 22, height: 22)
        .animation(Motion.animation(Motion.feedback), value: added)
    }
}

/// A chevron that turns when its group opens.
struct DisclosureChevron: View {
    let expanded: Bool

    var body: some View {
        Image(systemName: "chevron.right")
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(.secondary)
            .rotationEffect(.degrees(expanded ? 90 : 0))
            .animation(Motion.animation(Motion.feedback), value: expanded)
            .frame(width: 14)
            .accessibilityHidden(true)
    }
}

/// A row that tints a little under the pointer (feedback, no layout change).
struct RowHover: ViewModifier {
    @State private var hovering = false

    func body(content: Content) -> some View {
        content
            .background {
                RoundedRectangle(cornerRadius: Theme.Radius.tile, style: .continuous)
                    .fill(Theme.depth[0].opacity(hovering ? 0.45 : 0))
                    .padding(.horizontal, -8)
            }
            .onHover { inside in
                withAnimation(Motion.animation(Motion.feedback)) { hovering = inside }
            }
    }
}

extension View {
    func rowHover() -> some View { modifier(RowHover()) }
}

/// Rows entering and leaving a list: a short fade and settle in, a
/// quicker fade out, so a cleaned row never lingers.
extension AnyTransition {
    static var row: AnyTransition {
        .asymmetric(insertion: .opacity.combined(with: .scale(scale: 0.98, anchor: .top)),
                    removal: .opacity.animation(Motion.exit))
    }
}

/// "~/Library/Caches" for a display path.
func homeRelative(_ path: String) -> String {
    let home = Catalog.home
    if path == home { return "~" }
    return path.hasPrefix(home + "/") ? "~" + path.dropFirst(home.count) : path
}

/// Opens an app by its name from the standard folders, looked up off the
/// main thread when the button is pressed.
enum AppOpener {
    static func candidates(for name: String) -> [String] {
        let file = name.hasSuffix(".app") ? name : name + ".app"
        return ["/Applications", "/System/Applications", NSHomeDirectory() + "/Applications",
                "/Applications/Utilities", "/System/Applications/Utilities"].map { $0 + "/" + file }
    }

    @MainActor
    static func open(_ name: String, fallback: String) {
        let paths = candidates(for: name)
        Task {
            let found = await Task.detached(priority: .userInitiated) {
                paths.first { FileManager.default.fileExists(atPath: $0) }
            }.value
            if let found {
                _ = try? await NSWorkspace.shared.openApplication(at: URL(fileURLWithPath: found), configuration: .init())
            } else {
                Finder.reveal(fallback)
            }
        }
    }
}

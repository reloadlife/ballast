import SwiftUI

/// The Ballast dock: the Cleanup List gathered at the bottom of the detail
/// column as merging Liquid Glass capsules. Reading order: item count, total
/// bytes, outstanding review count (magenta), and "Review List". At compact
/// widths, outstanding decisions stay visible ahead of secondary detail.
struct BallastDock: View {
    let count: Int
    let bytes: Int64
    /// Items that need a decision before they can be cleaned (quit first,
    /// unticked caution): a hazard the user can act on, so magenta.
    var needsYou = 0
    /// Items still being measured after a drop from Finder.
    var measuring = 0
    let review: () -> Void

    @Namespace private var glass

    var body: some View {
        Button(action: review) {
            // Wide: every capsule. Compact: count, outstanding decisions, Review List.
            ViewThatFits(in: .horizontal) {
                capsules(compact: false)
                capsules(compact: true)
            }
        }
        .buttonStyle(DockButtonStyle())
        .help("Open the Cleanup List")
        .accessibilityLabel("Review Cleanup List")
        .accessibilityValue(accessibilityValue)
        .accessibilityHint("Opens the Cleanup List")
        .animation(Motion.animation(Motion.layout), value: shape)
    }

    /// What changes the dock's shape; animating on this, not the plan array.
    private var shape: [Int64] { [Int64(count), bytes, Int64(needsYou), Int64(measuring)] }

    private func capsules(compact: Bool) -> some View {
        GlassEffectContainer(spacing: 14) {
            HStack(spacing: 6) {
                HStack(spacing: 6) {
                    Image(systemName: "tray.full.fill")
                        .foregroundStyle(Theme.sea)
                    Text(count.formatted())
                        .font(.body.weight(.semibold).monospacedDigit())
                        .contentTransition(.numericText(value: Double(count)))
                    if !compact {
                        Text(count == 1 ? "item" : "items").foregroundStyle(.secondary)
                    }
                    if measuring > 0 {
                        ProgressView().controlSize(.mini)
                    }
                }
                .dockCapsule()
                .glassEffectID("count", in: glass)

                if !compact && bytes > 0 {
                    Sounding(bytes: bytes, font: Theme.sounding.weight(.semibold))
                        .dockCapsule()
                        .glassEffectID("bytes", in: glass)
                }

                if needsYou > 0 {
                    Label(compact ? "\(needsYou)" : "\(needsYou) need review", systemImage: "hand.raised.fill")
                        .font(.body.weight(.medium).monospacedDigit())
                        .foregroundStyle(Theme.hazard)
                        .contentTransition(.numericText(value: Double(needsYou)))
                        .dockCapsule()
                        .glassEffectID("needs", in: glass)
                }

                Text(compact ? "List" : "Review List")
                    .font(.body.weight(.semibold))
                    .foregroundStyle(Theme.sea)
                    .dockCapsule(tint: Theme.sea.opacity(0.14))
                    .glassEffectID("review", in: glass)
            }
            .lineLimit(1)
        }
    }

    private var accessibilityValue: String {
        var parts = ["\(count) \(count == 1 ? "item" : "items")"]
        if bytes > 0 { parts.append(bytes.bytes) }
        if needsYou > 0 { parts.append("\(needsYou) need review") }
        if measuring > 0 { parts.append("measuring \(measuring)") }
        return parts.joined(separator: ", ")
    }
}

private extension View {
    func dockCapsule(tint: Color? = nil) -> some View {
        padding(.horizontal, 14)
            .padding(.vertical, 8)
            .glassEffect(tint.map { Glass.regular.tint($0).interactive() } ?? Glass.regular.interactive(), in: .capsule)
    }
}

/// The dock is all glass: pressing it dips it a touch (feedback motion).
private struct DockButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.98 : 1)
            .animation(Motion.animation(Motion.feedback), value: configuration.isPressed)
            .contentShape(.capsule)
    }
}

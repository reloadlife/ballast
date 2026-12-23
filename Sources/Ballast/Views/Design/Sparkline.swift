import SwiftUI

/// Live line-and-area sparkline rendered in Ballast's Chart Under Glass style.
/// Used in the topbar hover monitor and the main System Monitor screen.
struct SparklineChart: View {
    let values: [Double]
    /// Fixed upper bound (e.g. 1.0 for percentages); nil auto-scales to peak.
    var maxValue: Double? = 1.0
    var tint: Color = Theme.sea
    var fillOpacity: Double = 0.22
    var lineWidth: CGFloat = 1.5

    var body: some View {
        Canvas { context, size in
            guard size.width > 2, size.height > 2 else { return }
            let peak: Double
            if let fixed = maxValue, fixed > 0 {
                peak = fixed
            } else {
                peak = max(values.max() ?? 0, 1)
            }

            let count = max(values.count, 2)
            let samples: [Double]
            if values.isEmpty {
                samples = [0, 0]
            } else if values.count == 1 {
                samples = [values[0], values[0]]
            } else {
                samples = values
            }

            let stepX = size.width / CGFloat(max(count - 1, 1))
            let startOffset = size.width - CGFloat(samples.count - 1) * stepX

            var line = Path()
            var area = Path()

            for (index, raw) in samples.enumerated() {
                let x = startOffset + CGFloat(index) * stepX
                let norm = min(max(raw / peak, 0), 1)
                let y = size.height - CGFloat(norm) * (size.height - lineWidth) - lineWidth / 2
                let pt = CGPoint(x: x, y: y)
                if index == 0 {
                    line.move(to: pt)
                    area.move(to: CGPoint(x: x, y: size.height))
                    area.addLine(to: pt)
                } else {
                    line.addLine(to: pt)
                    area.addLine(to: pt)
                }
            }
            if let lastX = samples.indices.last.map({ startOffset + CGFloat($0) * stepX }) {
                area.addLine(to: CGPoint(x: lastX, y: size.height))
                area.closeSubpath()
            }

            let gradient = Gradient(colors: [tint.opacity(fillOpacity), tint.opacity(0.02)])
            context.fill(area, with: .linearGradient(gradient, startPoint: .zero, endPoint: CGPoint(x: 0, y: size.height)))
            context.stroke(line, with: .color(tint), style: StrokeStyle(lineWidth: lineWidth, lineCap: .round, lineJoin: .round))
        }
        .accessibilityHidden(true)
    }
}

/// Dual-series sparkline for Download/Upload or Disk Read/Write.
struct DualSparklineChart: View {
    let primary: [Double]
    let secondary: [Double]
    var primaryTint: Color = Theme.sea
    var secondaryTint: Color = Theme.depth[1]

    private var peak: Double {
        max(primary.max() ?? 0, secondary.max() ?? 0, 1024)
    }

    var body: some View {
        ZStack {
            SparklineChart(values: secondary, maxValue: peak, tint: secondaryTint, fillOpacity: 0.14, lineWidth: 1.25)
            SparklineChart(values: primary, maxValue: peak, tint: primaryTint, fillOpacity: 0.22, lineWidth: 1.5)
        }
    }
}

/// Stacked horizontal composition bar for memory breakdown (App / Wired / Compressed / Cached).
struct MemoryCompositionBar: View {
    let memory: MemorySnapshot
    var height: CGFloat = 10

    var body: some View {
        GeometryReader { geo in
            let total = Double(max(memory.total, 1))
            let appW = geo.size.width * min(Double(memory.app) / total, 1)
            let wiredW = geo.size.width * min(Double(memory.wired) / total, 1)
            let compW = geo.size.width * min(Double(memory.compressed) / total, 1)
            let cachedW = geo.size.width * min(Double(memory.cached) / total, 1)

            ZStack(alignment: .leading) {
                Theme.water
                HStack(spacing: 1) {
                    if appW > 0.5 { Rectangle().fill(Theme.depth[4]).frame(width: appW) }
                    if wiredW > 0.5 { Rectangle().fill(Theme.depth[3]).frame(width: wiredW) }
                    if compW > 0.5 { Rectangle().fill(Theme.depth[2]).frame(width: compW) }
                    if cachedW > 0.5 { Rectangle().fill(Theme.depth[0]).frame(width: cachedW) }
                    Spacer(minLength: 0)
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: height / 2, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: height / 2, style: .continuous)
                    .strokeBorder(Theme.contour, lineWidth: 0.5)
            )
        }
        .frame(height: height)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Memory usage")
        .accessibilityValue("\(memory.percent) percent used")
    }
}

// MARK: - Minimal Topbar Custom Glyphs

/// Custom 3-bar vertical micro-meter glyph for the macOS menu bar (CPU).
/// Crisp at 12×12 pt with zero text clutter.
struct MenuBarCPUGlyph: View {
    let load: Double
    var alert: Bool = false

    var body: some View {
        let clamped = min(max(load, 0), 1)
        let tint: Color = alert ? Theme.hazard : .primary
        Canvas { context, size in
            let barCount = 3
            let spacing: CGFloat = 1.5
            let barW = (size.width - spacing * CGFloat(barCount - 1)) / CGFloat(barCount)
            // Three staggered threshold heights give an instant visual curve.
            let levels: [Double] = [
                min(max(clamped * 1.15, 0.16), 1),
                min(max(clamped * 0.92 + 0.08, 0.16), 1),
                min(max(clamped * 0.72 + 0.06, 0.14), 1),
            ]
            for idx in 0..<barCount {
                let x = CGFloat(idx) * (barW + spacing)
                let track = CGRect(x: x, y: 0, width: barW, height: size.height)
                context.fill(Path(roundedRect: track, cornerRadius: barW / 2), with: .color(tint.opacity(0.22)))
                let h = max(size.height * CGFloat(levels[idx]), barW)
                let fill = CGRect(x: x, y: size.height - h, width: barW, height: h)
                context.fill(Path(roundedRect: fill, cornerRadius: barW / 2), with: .color(tint))
            }
        }
        .frame(width: 11, height: 11)
        .accessibilityHidden(true)
    }
}

/// Custom circular ring gauge glyph for the macOS menu bar (Memory).
struct MenuBarRingGlyph: View {
    let fraction: Double
    var alert: Bool = false
    var lineWidth: CGFloat = 2.0
    var size: CGFloat = 11.5

    var body: some View {
        let clamped = min(max(fraction, 0), 1)
        let tint: Color = alert ? Theme.hazard : .primary
        ZStack {
            Circle()
                .stroke(tint.opacity(0.22), lineWidth: lineWidth)
            Circle()
                .trim(from: 0, to: max(clamped, 0.04))
                .stroke(tint, style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// Compact circular progress ring used inside the hover monitor cards.
struct MiniRingGauge: View {
    let fraction: Double
    var tint: Color = Theme.sea
    var size: CGFloat = 30
    var lineWidth: CGFloat = 3.2

    var body: some View {
        let clamped = min(max(fraction, 0), 1)
        ZStack {
            Circle()
                .stroke(Color.primary.opacity(0.10), lineWidth: lineWidth)
            Circle()
                .trim(from: 0, to: max(clamped, 0.03))
                .stroke(tint, style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}


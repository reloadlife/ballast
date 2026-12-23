import SwiftUI

/// Smooth live line-and-area sparkline rendered with midpoint quadratic curves.
/// Used in the topbar hover monitor and the main System Monitor screen.
struct SparklineChart: View {
    let values: [Double]
    /// Fixed upper bound (e.g. 1.0 for percentages); nil auto-scales to peak.
    var maxValue: Double? = 1.0
    var tint: Color = Theme.sea
    var fillOpacity: Double = 0.18
    var lineWidth: CGFloat = 1.5
    var showEndDot: Bool = false

    var body: some View {
        Canvas { context, size in
            guard size.width > 2, size.height > 2 else { return }
            let peak: Double
            if let fixed = maxValue, fixed > 0 {
                peak = fixed
            } else {
                peak = max(values.max() ?? 0, 1)
            }

            let samples: [Double]
            if values.isEmpty {
                samples = [0, 0]
            } else if values.count == 1 {
                samples = [values[0], values[0]]
            } else {
                samples = values
            }

            let count = max(samples.count, 2)
            let insetY = lineWidth + 1.5
            let usableHeight = max(size.height - insetY * 2, 1)
            let stepX = size.width / CGFloat(max(count - 1, 1))
            let startOffset = size.width - CGFloat(samples.count - 1) * stepX

            var points: [CGPoint] = []
            points.reserveCapacity(samples.count)
            for (index, raw) in samples.enumerated() {
                let x = startOffset + CGFloat(index) * stepX
                let norm = min(max(raw / peak, 0), 1)
                let y = size.height - insetY - CGFloat(norm) * usableHeight
                points.append(CGPoint(x: x, y: y))
            }

            guard let first = points.first, let last = points.last else { return }

            var line = Path()
            line.move(to: first)
            if points.count == 2 {
                line.addLine(to: last)
            } else {
                for i in 1..<points.count {
                    let prev = points[i - 1]
                    let curr = points[i]
                    let mid = CGPoint(x: (prev.x + curr.x) * 0.5, y: (prev.y + curr.y) * 0.5)
                    line.addQuadCurve(to: mid, control: prev)
                }
                line.addLine(to: last)
            }

            var area = line
            area.addLine(to: CGPoint(x: last.x, y: size.height))
            area.addLine(to: CGPoint(x: first.x, y: size.height))
            area.closeSubpath()

            let gradient = Gradient(colors: [tint.opacity(fillOpacity), tint.opacity(0.0)])
            context.fill(area, with: .linearGradient(gradient, startPoint: .zero, endPoint: CGPoint(x: 0, y: size.height)))
            context.stroke(line, with: .color(tint), style: StrokeStyle(lineWidth: lineWidth, lineCap: .round, lineJoin: .round))

            if showEndDot {
                let r: CGFloat = 2.4
                let dotRect = CGRect(x: last.x - r, y: last.y - r, width: r * 2, height: r * 2)
                context.fill(Path(ellipseIn: dotRect), with: .color(tint))
            }
        }
        .accessibilityHidden(true)
    }
}

/// Dual-series sparkline for Download/Upload or Disk Read/Write.
struct DualSparklineChart: View {
    let primary: [Double]
    let secondary: [Double]
    var primaryTint: Color = Theme.sea
    var secondaryTint: Color = Color.secondary.opacity(0.65)

    private var peak: Double {
        max(primary.max() ?? 0, secondary.max() ?? 0, 1024)
    }

    var body: some View {
        ZStack {
            SparklineChart(values: secondary, maxValue: peak, tint: secondaryTint, fillOpacity: 0.10, lineWidth: 1.2)
            SparklineChart(values: primary, maxValue: peak, tint: primaryTint, fillOpacity: 0.18, lineWidth: 1.5)
        }
    }
}

/// Stacked horizontal composition bar for memory breakdown (App / Wired / Compressed / Cached).
struct MemoryCompositionBar: View {
    let memory: MemorySnapshot
    var height: CGFloat = 7

    var body: some View {
        GeometryReader { geo in
            let total = Double(max(memory.total, 1))
            let appW = geo.size.width * min(Double(memory.app) / total, 1)
            let wiredW = geo.size.width * min(Double(memory.wired) / total, 1)
            let compW = geo.size.width * min(Double(memory.compressed) / total, 1)
            let cachedW = geo.size.width * min(Double(memory.cached) / total, 1)

            ZStack(alignment: .leading) {
                Color.primary.opacity(0.07)
                HStack(spacing: 1) {
                    if appW > 0.5 { Rectangle().fill(Theme.depth[4]).frame(width: appW) }
                    if wiredW > 0.5 { Rectangle().fill(Theme.depth[3]).frame(width: wiredW) }
                    if compW > 0.5 { Rectangle().fill(Theme.depth[2]).frame(width: compW) }
                    if cachedW > 0.5 { Rectangle().fill(Theme.depth[0]).frame(width: cachedW) }
                    Spacer(minLength: 0)
                }
            }
            .clipShape(Capsule())
        }
        .frame(height: height)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Memory usage")
        .accessibilityValue("\(memory.percent) percent used")
    }
}

// MARK: - Minimal Custom Glyphs

/// Custom 3-bar vertical micro-meter glyph for the macOS menu bar (CPU).
/// Crisp at 11×11 pt with zero text clutter.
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

/// Distinct stacked horizontal memory-bank glyph so Memory never looks identical
/// to the CPU chip icon in compact tab bars.
struct MemoryBarsGlyph: View {
    var size: CGFloat = 12.5

    var body: some View {
        Canvas { context, sz in
            let stroke = StrokeStyle(lineWidth: 1.35, lineCap: .round, lineJoin: .round)
            let h = sz.height
            let w = sz.width
            // Top bar (wide filled capsule outline)
            let top = CGRect(x: 1, y: h * 0.14, width: w - 2, height: h * 0.28)
            context.stroke(Path(roundedRect: top, cornerRadius: 2), with: .foreground, style: stroke)
            // Bottom bar (split into two memory banks)
            let left = CGRect(x: 1, y: h * 0.58, width: (w - 4.5) * 0.56, height: h * 0.28)
            let right = CGRect(x: left.maxX + 2.5, y: h * 0.58, width: w - 1 - (left.maxX + 2.5), height: h * 0.28)
            context.stroke(Path(roundedRect: left, cornerRadius: 2), with: .foreground, style: stroke)
            context.stroke(Path(roundedRect: right, cornerRadius: 2), with: .foreground, style: stroke)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

/// Compact circular progress ring used inside monitor detail headers.
struct MiniRingGauge: View {
    let fraction: Double
    var tint: Color = Theme.sea
    var size: CGFloat = 30
    var lineWidth: CGFloat = 3.0

    var body: some View {
        let clamped = min(max(fraction, 0), 1)
        ZStack {
            Circle()
                .stroke(Color.primary.opacity(0.09), lineWidth: lineWidth)
            Circle()
                .trim(from: 0, to: max(clamped, 0.03))
                .stroke(tint, style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
                .rotationEffect(.degrees(-90))
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

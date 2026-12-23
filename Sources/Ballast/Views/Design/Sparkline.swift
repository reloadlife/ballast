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

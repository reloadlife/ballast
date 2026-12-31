import SwiftUI

/// Where the space went lately: free space over time, then the folders
/// that grew. Kept for the startup disk only.
struct GrewView: View {
    let model: AppModel
    let explore: (String) -> Void

    var body: some View {
        if let drive = model.selectedDiskInfo {
            EmptyChart(symbol: "chart.xyaxis.line", title: "No history for \(drive.name)",
                       message: "Ballast records daily sizes for the startup disk only.") {
                Button("Show \(Paths.volumeName)") { Task { await model.selectDisk(.startup) } }.buttonStyle(.bordered)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ToolPage {
                if model.history.count >= 2 { HistorySection(points: model.history) }
                GrowthSection(model: model, explore: explore)
            }
        }
    }
}

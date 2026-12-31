import SwiftUI

/// The top of Suggestions: what can be cleaned safely as the screen's one
/// upright hero figure, what App caches and Music & media add on top, and
/// the screen's one primary action.
struct SuggestionsSummary: View {
    let reclaim: Reclaim
    /// What App caches and Music & media add, not counted in `reclaim`.
    let appCaches: Int64
    let media: Int64
    let canAddAll: Bool
    var loading = false
    var addAll: () -> Void = {}

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .bottom, spacing: 24) {
                figure
                Spacer(minLength: 12)
                action
            }
            VStack(alignment: .leading, spacing: 14) {
                figure
                action
            }
        }
    }

    private var figure: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .lastTextBaseline, spacing: 10) {
                ReclaimFigure(reclaim: reclaim, font: Theme.hero(40))
                    .loadingShimmer(loading)
                Text("safe to clean")
                    .font(.title3)
                    .foregroundStyle(.secondary)
            }
            if let atLeast = reclaim.atLeast, atLeast < reclaim.most {
                Text("Up to \(reclaim.most.bytes) if every folder that shares files goes too.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            if let extra {
                Text(extra)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Text("Caches and build files recreate automatically. Empty Trash is handled separately.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 2)
        }
        .accessibilityElement(children: .combine)
    }

    private var action: some View {
        Button("Add All Safe Items", systemImage: "plus", action: addAll)
            .buttonStyle(.ink)
            .disabled(!canAddAll)
            .help(canAddAll ? "Add every safe cache and build folder to the Cleanup List (excludes Empty Trash)"
                            : "Every safe cache and build folder is already on the Cleanup List")
    }

    /// "Another 3.1 GB in app caches and 1.2 GB in music and media can go on
    /// the list too." Only what can be added: media that Ballast can only
    /// guide you through stays out, though its section total counts it.
    private var extra: String? {
        var parts: [String] = []
        if appCaches > 0 { parts.append("\(appCaches.bytes) in app caches") }
        if media > 0 { parts.append("\(media.bytes) in music and media") }
        guard !parts.isEmpty else { return nil }
        return "Another " + parts.joined(separator: " and ") + " can go on the list too. Review those before cleaning."
    }
}

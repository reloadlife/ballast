import SwiftUI

/// Home's shape in skeleton while the saved index opens at launch:
/// the figure, its list and a few rows, shimmering only while it loads. Bounded:
/// if the index hasn't opened after `patience`, it shows `fallback` (the
/// welcome and its Scan button), so it can never wait forever.
struct OpeningHome<Fallback: View>: View {
    var patience: Duration = .seconds(8)
    @ViewBuilder var fallback: Fallback
    @State private var gaveUp = false

    var body: some View {
        Group {
            if gaveUp {
                fallback
                    .transition(.opacity)
            } else {
                HomeSkeleton()
                    .transition(.opacity.animation(Motion.exit))
            }
        }
        .task {
            guard (try? await Task.sleep(for: patience)) != nil else { return }
            Motion.with(Motion.state) { gaveUp = true }
        }
    }
}

/// Placeholder Home: the figure, what's on the disk and the first rows,
/// in the shapes they'll take.
struct HomeSkeleton: View {
    var body: some View {
        // Not a ScrollView: a placeholder never scrolls, and the top of the
        // page is all it needs to show.
        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: Theme.Space.section) {
                HStack(spacing: Theme.Space.section) {
                    VStack(alignment: .leading, spacing: 16) {
                        RoundedRectangle(cornerRadius: Theme.Radius.card).frame(width: 270, height: 84)
                        ForEach([150, 240, 210, 230, 190], id: \.self) { width in
                            RoundedRectangle(cornerRadius: Theme.Radius.bar).frame(width: CGFloat(width), height: 12)
                        }
                    }
                    Spacer(minLength: 0)
                }
                .frame(height: 380)
                .foregroundStyle(Theme.depth[0])
                .loadingShimmer(true)

                SkeletonRows(count: 4).padding(.horizontal, Theme.Space.inset).chartSurface()
            }
            .frame(maxWidth: Theme.Space.columnMax, alignment: .leading)
            .padding(.horizontal, Theme.Space.pageX)
            .padding(.vertical, Theme.Space.section)
            .frame(maxWidth: .infinity)
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .clipped()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Opening the disk index")
    }
}

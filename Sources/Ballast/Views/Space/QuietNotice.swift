import SwiftUI

/// A notice on the water: a symbol, what's going on, what to do about it,
/// and its actions at the trailing edge (or under the text when narrow).
struct QuietNotice<Actions: View>: View {
    let symbol: String
    let title: String
    let detail: String
    @ViewBuilder var actions: Actions

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: Theme.Space.gap) {
                icon
                text
                Spacer(minLength: Theme.Space.gap)
                HStack(spacing: 8) { actions }
            }
            HStack(alignment: .top, spacing: Theme.Space.gap) {
                icon
                VStack(alignment: .leading, spacing: 8) {
                    text
                    HStack(spacing: 8) { actions }
                }
                Spacer(minLength: 0)
            }
        }
        .padding(.vertical, 4)
    }

    private var icon: some View {
        Image(systemName: symbol)
            .foregroundStyle(.secondary)
            .frame(width: 22)
            .accessibilityHidden(true)
    }

    private var text: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title)
            Text(detail)
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }
}

extension QuietNotice where Actions == EmptyView {
    init(symbol: String, title: String, detail: String) {
        self.init(symbol: symbol, title: title, detail: detail) { EmptyView() }
    }
}

/// A one-line state inside a section ("No folder grew by more than…"),
/// with an optional next step. Smaller than EmptyChart, which is for a
/// whole screen.
struct ChartNote: View {
    let symbol: String
    let text: String
    var action: (title: String, perform: () -> Void)?
    var isEnabled = true

    var body: some View {
        HStack(alignment: .center, spacing: Theme.Space.gap) {
            Image(systemName: symbol)
                .foregroundStyle(Theme.sea)
                .frame(width: 22)
                .accessibilityHidden(true)
            Text(text)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            if let action {
                Button(action.title, action: action.perform)
                    .buttonStyle(.bordered)
                    .disabled(!isEnabled)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, Theme.Space.rowY + 2)
    }
}

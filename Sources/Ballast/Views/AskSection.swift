import SwiftUI

/// Ask in your own words. The answer is Ballast's own list and figures;
/// Apple's on-device model only works out which ones were meant.
struct AskSection: View {
    let model: AppModel
    let go: (Screen) -> Void
    let explore: (String) -> Void

    @State private var question = ""
    @State private var answer: AskAnswer?
    @State private var isAsking = false
    @State private var failed = false
    @State private var verdicts = RowItems()
    @State private var asking: Task<Void, Never>?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "text.magnifyingglass").foregroundStyle(.secondary).frame(width: 22).accessibilityHidden(true)
                TextField("Ask about this Mac", text: $question, prompt: Text("Videos I haven't touched in a year"))
                    .textFieldStyle(.plain)
                    .font(.title3)
                    .onSubmit(ask)
                    .accessibilityHint("Answered on this Mac by Apple Intelligence")
                if isAsking {
                    ProgressView().controlSize(.small)
                } else if answer != nil || failed {
                    Button("Clear", systemImage: "xmark", action: clear)
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .foregroundStyle(.secondary)
                        .frame(width: 24, height: 24)
                        .help("Clear the answer")
                } else {
                    Text("Stays on this Mac").font(.callout).foregroundStyle(.secondary)
                }
            }
            .padding(.vertical, 12)
            if failed {
                ChartDivider(leading: 32)
                Text("That didn't make sense to Ballast. Try “files over 5 GB” or “what got bigger this week”.")
                    .foregroundStyle(.secondary)
                    .padding(.vertical, 12)
                    .transition(.opacity)
            } else if let answer {
                ChartDivider(leading: 32)
                AskResult(answer: answer, verdicts: verdicts, isPlanned: model.isPlannedOrCovered, open: open,
                          toggle: { item in Motion.with(Motion.feedback) { model.toggle(item) } }, more: { go(answer.screen) })
                    .transition(.opacity)
            }
        }
        .padding(.horizontal, Theme.Space.inset)
        .chartSurface()
        .onDisappear { asking?.cancel() }
    }

    private func ask() {
        let asked = question.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !asked.isEmpty else { return clear() }
        asking?.cancel()
        isAsking = true
        asking = Task {
            let found = try? await model.answer(asked)
            guard !Task.isCancelled else { return }
            verdicts = RowItems()
            Motion.with(Motion.state) {
                isAsking = false
                answer = found
                failed = found == nil
            }
            // Apps are uninstalled from Big Files, which takes their data too.
            let rows = found?.rows.filter { $0.kind != .app } ?? []
            let items = await model.resolve(rows.map {
                RowRequest(name: $0.name, path: $0.path, bytes: $0.bytes, isDirectory: $0.kind == .folder)
            })
            if !Task.isCancelled { verdicts = items }
        }
    }

    private func clear() {
        asking?.cancel()
        question = ""
        Motion.with(Motion.exit) {
            isAsking = false
            answer = nil
            failed = false
        }
    }

    private func open(_ row: AskAnswer.Row) {
        switch row.kind {
        case .file: QuickLook.toggle(row.path)
        case .folder: explore(row.path)
        case .app: Finder.reveal(row.path)
        }
    }
}

/// Takes values, so the snapshot tests can render it.
struct AskResult: View {
    let answer: AskAnswer
    var verdicts = RowItems()
    var isPlanned: (String) -> Bool = { _ in false }
    var open: (AskAnswer.Row) -> Void = { _ in }
    var toggle: (PlanItem) -> Void = { _ in }
    var more: () -> Void = {}

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline) {
                Text(answer.title)
                    .font(.title3.weight(.semibold))
                    .monospacedDigit()
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                Spacer(minLength: 12)
                Button("Open \(answer.screen.rawValue)", action: more).buttonStyle(.bordered)
            }
            .padding(.vertical, 8)
            ForEach(answer.rows) { row in
                ChartRow(name: row.name, path: row.path, level: verdicts.level(row.path),
                         add: row.kind == .app ? .unavailable : verdicts.state(row.path, isPlanned: isPlanned(row.path)),
                         showsChevron: row.kind == .folder,
                         accessibilityHint: hint(row.kind),
                         action: { open(row) },
                         toggle: { verdicts.item(row.path).map(toggle) }) {
                    ChartRowText(name: row.name, detail: (row.path as NSString).deletingLastPathComponent.replacingOccurrences(of: Catalog.home, with: "~"),
                                 fraction: Double(row.bytes) / Double(max(answer.rows[0].bytes, 1)), bytes: row.bytes) {
                        Image(nsImage: Icons.icon(for: row.path)).resizable().frame(width: 22, height: 22).accessibilityHidden(true)
                    }
                } menu: {
                    Button("Show in Finder") { Finder.reveal(row.path) }
                }
            }
            .padding(.horizontal, -12)
        }
        .padding(.bottom, 8)
    }

    private func hint(_ kind: AskAnswer.Kind) -> String {
        switch kind {
        case .file: "Shows a preview"
        case .folder: "Opens in Disk"
        case .app: "Shows in Finder"
        }
    }
}

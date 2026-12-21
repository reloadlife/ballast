import Foundation

/// Discovers individual local AI models across Ollama (`ollama rm`),
/// Hugging Face Hub, LM Studio, and MLX caches so users can remove specific
/// multi-GB models rather than wiping an entire cache folder.
enum AIModelsCleaner {
    struct OllamaModel: Sendable, Equatable {
        let name: String
        let bytes: Int64
    }

    static let minimumBytes: Int64 = 100 << 20

    /// Parses tabular output from `ollama list`:
    /// `NAME    ID    SIZE    MODIFIED`
    static func parseOllamaList(_ output: String) -> [OllamaModel] {
        var models: [OllamaModel] = []
        for line in output.split(whereSeparator: \.isNewline).dropFirst() {
            let parts = line.split(whereSeparator: \.isWhitespace).map(String.init)
            guard parts.count >= 4 else { continue }
            let name = parts[0]
            // SIZE is two tokens like "4.7" "GB" (or one token like "4.7GB").
            let bytes: Int64?
            if let combined = DockerCleaner.parseDockerSize(parts[2] + parts[3]) {
                bytes = combined
            } else {
                bytes = DockerCleaner.parseDockerSize(parts[2])
            }
            if let bytes, bytes > 0, isSafeModelName(name) {
                models.append(OllamaModel(name: name, bytes: bytes))
            }
        }
        return models.sorted { $0.bytes > $1.bytes }
    }

    static func isSafeModelName(_ name: String) -> Bool {
        !name.isEmpty && name.allSatisfy { $0.isLetter || $0.isNumber || "._-:/@".contains($0) }
    }

    static func liveOllamaModels(timeout: Duration = .seconds(4)) -> [OllamaModel] {
        let path = CommandEnvironment.path()
        guard let ollama = CommandEnvironment.locate("ollama", path: path) else { return [] }
        guard let result = try? CommandRunner.runSync(
            ollama, ["list"], timeout: timeout, environment: CommandEnvironment.tools(path: path)
        ), result.succeeded else { return [] }
        return parseOllamaList(result.output)
    }

    /// Converts `"models--meta-llama--Llama-3.1-8B"` → `"meta-llama/Llama-3.1-8B"`.
    static func readableHuggingFaceName(_ folder: String) -> String {
        let stripped = folder.hasPrefix("models--") ? String(folder.dropFirst("models--".count))
            : folder.hasPrefix("datasets--") ? String(folder.dropFirst("datasets--".count)) : folder
        return stripped.replacingOccurrences(of: "--", with: "/")
    }

    static func results(
        _ db: IndexDB,
        home: String = NSHomeDirectory(),
        ollamaModels: [OllamaModel]? = nil,
        minimumBytes: Int64 = minimumBytes
    ) -> [ScanResult] {
        func lookup(_ display: String) -> DirRow? {
            let indexed = Paths.onVolume(display)
            guard let found = (try? db.locate(indexed))?.last, found.path == indexed, found.row.err == 0 else { return nil }
            return found.row
        }
        func children(_ display: String) -> [DirRow] {
            guard let row = lookup(display) else { return [] }
            return (try? db.children(of: row.id)) ?? []
        }

        var found: [ScanResult] = []

        // 1. Ollama models via `ollama rm <model>` (handles shared blob refcounting).
        let ollamaRoot = "\(home)/.ollama/models"
        let models = ollamaModels ?? (FileManager.default.fileExists(atPath: ollamaRoot) ? liveOllamaModels() : [])
        for model in models where model.bytes >= minimumBytes {
            // Distinct path under ~/.ollama/models/manifests so each model has a stable id.
            let safeSlug = model.name.replacingOccurrences(of: ":", with: "/")
            let path = "\(ollamaRoot)/manifests/\(safeSlug)"
            found.append(ScanResult(
                target: Target(name: "Ollama model: \(model.name)", path: path,
                               category: .developer, action: .command("ollama rm \(Catalog.shellQuote(model.name))")),
                bytes: model.bytes
            ))
        }

        // 2. Hugging Face Hub models & datasets (~/.cache/huggingface/hub/models--*).
        let hfHub = "\(home)/.cache/huggingface/hub"
        for entry in children(hfHub) where entry.total >= minimumBytes && entry.err == 0
            && (entry.name.hasPrefix("models--") || entry.name.hasPrefix("datasets--")) {
            let kind = entry.name.hasPrefix("datasets--") ? "Hugging Face dataset" : "Hugging Face model"
            let label = readableHuggingFaceName(entry.name)
            found.append(ScanResult(
                target: Target(name: "\(kind): \(label)", path: "\(hfHub)/\(entry.name)",
                               category: .developer, action: .remove),
                bytes: entry.total, newest: entry.newest
            ))
        }

        // 3. LM Studio models (~/.lmstudio/models/<org>/<repo> and ~/.cache/lm-studio/models/<org>/<repo>).
        for lmRoot in ["\(home)/.lmstudio/models", "\(home)/.cache/lm-studio/models"] {
            for org in children(lmRoot) where org.err == 0 && !org.name.hasPrefix(".") {
                let orgPath = "\(lmRoot)/\(org.name)"
                for repo in children(orgPath) where repo.total >= minimumBytes && repo.err == 0 {
                    found.append(ScanResult(
                        target: Target(name: "LM Studio model: \(org.name)/\(repo.name)",
                                       path: "\(orgPath)/\(repo.name)",
                                       category: .developer, action: .remove),
                        bytes: repo.total, newest: repo.newest
                    ))
                }
            }
        }

        // 4. MLX models (~/.cache/mlx/*).
        let mlxRoot = "\(home)/.cache/mlx"
        for entry in children(mlxRoot) where entry.total >= minimumBytes && entry.err == 0 {
            found.append(ScanResult(
                target: Target(name: "MLX model: \(entry.name)", path: "\(mlxRoot)/\(entry.name)",
                               category: .developer, action: .remove),
                bytes: entry.total, newest: entry.newest
            ))
        }

        return found
    }
}

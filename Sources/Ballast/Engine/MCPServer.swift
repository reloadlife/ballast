import Foundation

/// `Ballast mcp`: the agent commands as tools over the Model Context
/// Protocol, one JSON-RPC message per line on stdin and stdout.
///
/// Each call runs this binary again with the matching command. A server can
/// stay open for days, and in a process without a run loop the list of open
/// apps never changes: a fresh one always judges by what's open now.
enum MCPServer {
    static let versions = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"]

    static let instructions = """
    Ballast measures what fills this Mac's disk and cleans what is safe to remove. \
    Start with disk_status, then list_cleanable. Clean only what the person agreed to: call clean without confirm first, \
    show them the preview, then call it again with confirm. Cleaned items go to the Trash and put_back returns them; \
    their space comes back only when the person empties the Trash. Items with can_clean false need the person, in the Ballast app: \
    say why, and don't remove them another way.
    """

    struct Tool {
        let name, title, description: String
        var properties: [String: [String: Any]] = [:]
        var required: [String] = []
        /// Nil for tools that only read.
        var destructive: Bool?
        /// The command line for a call's arguments.
        let command: ([String: Any]) throws -> [String]
    }

    static var tools: [Tool] {
        let limit: [String: Any] = ["type": "integer", "minimum": 1, "description": "How many to return."]
        func path(_ text: String) -> [String: Any] { ["type": "string", "description": text] }
        return [
            Tool(name: "disk_status", title: "Disk status",
                 description: "Free space, capacity, what fills the disk, how much is safe to clean and when the disk was last scanned.") { _ in ["status"] },
            Tool(name: "list_cleanable", title: "List what can be cleaned",
                 description: "Caches, build output, developer tools' data and big untouched folders, largest first, each with a size, a verdict (safe, quit_app_first, check_first, blocked), the reason, and can_clean: whether the clean tool accepts it.",
                 properties: ["min_mb": ["type": "integer", "minimum": 0, "description": "Leave out anything smaller, in megabytes."], "limit": limit]) { arguments in
                try ["list"] + number(arguments, "min_mb", "--min") + number(arguments, "limit", "--limit")
            },
            Tool(name: "folder_sizes", title: "What fills a folder",
                 description: "The largest folders and files directly inside a folder, from Ballast's index, so it answers at once for any size of folder.",
                 properties: ["path": path("Absolute path of the folder. The home folder if left out."), "limit": limit]) { arguments in
                try ["folder"] + number(arguments, "limit", "--limit") + ["--"] + (arguments["path"] == nil ? [] : paths([arguments["path"] as Any]))
            },
            Tool(name: "explain_path", title: "Explain a path",
                 description: "What a file or folder is, which app or tool made it, what happens if it's removed, whether that is safe, and can_clean: whether the clean tool accepts it. Changes nothing.",
                 properties: ["path": path("Absolute path.")], required: ["path"]) { arguments in
                try ["explain", "--"] + paths([arguments["path"] as Any])
            },
            Tool(name: "update_index", title: "Scan for changes",
                 description: "Brings Ballast's index up to date. Usually seconds; full takes minutes, so ask first. Needs Full Disk Access for the app that runs this server; the open Ballast app also updates the index on its own.",
                 properties: ["full": ["type": "boolean", "description": "Read the whole disk again."]], destructive: false) { arguments in
                ["scan"] + (arguments["full"] as? Bool == true ? ["--full"] : [])
            },
            Tool(name: "clean", title: "Move to the Trash",
                 description: "Moves items from list_cleanable to the Trash. Without confirm it only returns a preview. Set confirm only after the person has seen the preview and agreed. Every item is checked again first, and anything not safe is refused with the reason.",
                 properties: ["paths": ["type": "array", "items": ["type": "string"], "minItems": 1, "description": "Paths exactly as list_cleanable returned them."],
                              "confirm": ["type": "boolean", "description": "True to do it; a preview otherwise."]],
                 required: ["paths"], destructive: true) { arguments in
                guard let list = arguments["paths"] as? [Any], !list.isEmpty else { throw AgentCommands.Failure(message: "paths must be a list of paths.") }
                return try ["clean"] + (arguments["confirm"] as? Bool == true ? ["--yes"] : []) + ["--"] + paths(list)
            },
            Tool(name: "put_back", title: "Undo the last cleanup",
                 description: "Moves what the clean tool last put in the Trash back where it was. Nothing is overwritten.", destructive: false) { _ in ["undo"] },
        ]
    }

    private static func number(_ arguments: [String: Any], _ name: String, _ flag: String) throws -> [String] {
        guard let value = arguments[name] else { return [] }
        guard let number = value as? Int, number >= 0 else { throw AgentCommands.Failure(message: "\(name) must be a whole number.") }
        return [flag, String(number)]
    }

    private static func paths(_ values: [Any]) throws -> [String] {
        try values.map {
            guard let path = $0 as? String, path.hasPrefix("/") || path == "~" || path.hasPrefix("~/") else {
                throw AgentCommands.Failure(message: "Paths must be absolute.")
            }
            return path
        }
    }

    // MARK: Messages

    typealias Runner = ([String]) -> (output: String, succeeded: Bool)

    /// The answer to one message, or nil when it needs none.
    static func reply(to line: Data, run: Runner) -> [String: Any]? {
        guard let parsed = try? JSONSerialization.jsonObject(with: line) else { return failure(NSNull(), -32700, "That isn't JSON.") }
        guard let message = parsed as? [String: Any], let method = message["method"] as? String else {
            // Answers to requests; this server never sends any.
            if let message = parsed as? [String: Any], message["result"] != nil || message["error"] != nil { return nil }
            return failure(NSNull(), -32600, "Expected one JSON-RPC request.")
        }
        guard let id = message["id"], !(id is NSNull) else { return nil }
        let parameters = message["params"] as? [String: Any] ?? [:]
        func result(_ value: [String: Any]) -> [String: Any] { ["jsonrpc": "2.0", "id": id, "result": value] }

        switch method {
        case "initialize":
            let asked = parameters["protocolVersion"] as? String ?? ""
            return result([
                "protocolVersion": versions.contains(asked) ? asked : versions[0],
                "capabilities": ["tools": [String: Any]()],
                "serverInfo": ["name": "ballast", "title": "Ballast",
                               "version": Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "dev"],
                "instructions": instructions,
            ])
        case "ping":
            return result([:])
        case "tools/list":
            return result(["tools": tools.map { tool -> [String: Any] in
                var schema: [String: Any] = ["type": "object", "properties": tool.properties, "additionalProperties": false]
                if !tool.required.isEmpty { schema["required"] = tool.required }
                return ["name": tool.name, "title": tool.title, "description": tool.description, "inputSchema": schema,
                        "annotations": ["readOnlyHint": tool.destructive == nil, "destructiveHint": tool.destructive ?? false, "openWorldHint": false]]
            }])
        case "tools/call":
            guard let tool = tools.first(where: { $0.name == parameters["name"] as? String }) else {
                return failure(id, -32602, "Unknown tool.")
            }
            let answer: (output: String, succeeded: Bool)
            do {
                answer = run(try tool.command(parameters["arguments"] as? [String: Any] ?? [:]))
            } catch {
                answer = (error.localizedDescription, false)
            }
            return result(["content": [["type": "text", "text": answer.output]], "isError": !answer.succeeded])
        default:
            return failure(id, -32601, "Unknown method \(method).")
        }
    }

    private static func failure(_ id: Any, _ code: Int, _ message: String) -> [String: Any] {
        ["jsonrpc": "2.0", "id": id, "error": ["code": code, "message": message]]
    }

    // MARK: Serving

    /// Until stdin closes. One call at a time: cleaning and scanning must
    /// not overlap anyway.
    static func serve() {
        while let line = readLine() {
            guard !line.allSatisfy(\.isWhitespace), let answer = reply(to: Data(line.utf8), run: runSelf),
                  let data = try? JSONSerialization.data(withJSONObject: answer, options: .withoutEscapingSlashes) else { continue }
            FileHandle.standardOutput.write(data + Data("\n".utf8))
        }
    }

    private static func runSelf(_ arguments: [String]) -> (output: String, succeeded: Bool) {
        let process = Process()
        let pipe = Pipe()
        process.executableURL = Bundle.main.executableURL?.resolvingSymlinksInPath()
        // First after the command: whatever follows `--` is a path.
        process.arguments = [arguments[0], "--json"] + arguments.dropFirst()
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = pipe
        do { try process.run() } catch { return ("Ballast couldn't run: \(error.localizedDescription)", false) }
        let output = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        return (output.trimmingCharacters(in: .whitespacesAndNewlines), process.terminationStatus == 0)
    }
}

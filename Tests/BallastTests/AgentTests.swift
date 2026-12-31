import Foundation
import Testing
@testable import Ballast

/// What agents and the command line may do: only what's listed and safe,
/// only to the Trash, only once told to.
@Suite struct AgentTests {
    private func suggestion(_ path: String, _ category: Ballast.Category = .artifacts, _ action: CleanAction = .remove,
                            _ safety: Safety = .safe("Build output")) -> (ScanResult, PlanItem) {
        let result = ScanResult(target: Target(name: path, path: path, category: category, action: action), bytes: 1_000, newest: 0)
        return (result, PlanItem(name: path, path: path, bytes: 1_000, action: action, isDirectory: true, safety: safety, included: false))
    }

    @Test func onlyWhatIsListedAndSafeIsPicked() {
        let list = [
            suggestion("/p/a/node_modules"), suggestion("/p/a/node_modules/x/dist"),
            suggestion("/p/old", .stale, .remove, .safe("Old")),
            suggestion("/p/check", .artifacts, .remove, .caution("Look first")),
            suggestion("/p/open", .caches, .remove, .blocked("Protected")),
            suggestion("/p/npm", .caches, .command("npm cache clean --force")),
            suggestion("/p/.Trash", .caches, .emptyTrash),
        ]
        let (items, refused) = AgentCommands.pick(list.map(\.1.path) + ["/p", "/p/a", "/p/a/node_modules"], from: list)
        // The nested folder goes with the one around it.
        #expect(items.map(\.path) == ["/p/a/node_modules"])
        #expect(refused.map(\.path) == ["/p/old", "/p/check", "/p/open", "/p/npm", "/p/.Trash", "/p", "/p/a"])
        #expect(refused.first { $0.path == "/p/check" }?.note == "Look first")
    }

    @Test func optionsReadPathsAsTyped() throws {
        let options = try AgentCommands.Options(["--json", "--min", "50", "/private/tmp/x/", "/a/b/../c", "--", "/--yes", "--yes"])
        #expect(options.json && !options.yes && options.min == 50_000_000)
        #expect(options.paths.prefix(3) == ["/private/tmp/x", "/a/c", "/--yes"])
        #expect(options.paths.last?.hasSuffix("/--yes") == true)
        #expect(throws: AgentCommands.Failure.self) { try AgentCommands.Options(["--force"]) }
        #expect(throws: AgentCommands.Failure.self) { try AgentCommands.Options(["--limit", "many"]) }
    }

    @Test func olderLogsStillLoad() throws {
        let old = #"{"id":"6F9619FF-8B86-D011-B42D-00C04FC964FF","date":0,"permanent":false,"items":[]}"#
        #expect(try JSONDecoder().decode(CleanupRecord.self, from: Data(old.utf8)).agent == false)
        var record = CleanupRecord(permanent: false, items: [])
        record.agent = true
        #expect(try JSONDecoder().decode(CleanupRecord.self, from: JSONEncoder().encode(record)).agent)
    }

    // MARK: MCP

    /// Sends one message and returns the answer with the command line it ran.
    private func send(_ json: String, succeeds: Bool = true) -> (answer: [String: Any]?, ran: [String]?) {
        var ran: [String]?
        let answer = MCPServer.reply(to: Data(json.utf8)) { ran = $0; return ("{}", succeeds) }
        return (answer, ran)
    }

    private func call(_ tool: String, _ arguments: String) -> (answer: [String: Any]?, ran: [String]?) {
        send(#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"\#(tool)","arguments":\#(arguments)}}"#)
    }

    @Test func handshake() throws {
        let known = send(#"{"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#).answer
        #expect(known?["id"] as? String == "a")
        #expect((known?["result"] as? [String: Any])?["protocolVersion"] as? String == "2025-06-18")
        let unknown = send(#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#).answer
        #expect((unknown?["result"] as? [String: Any])?["protocolVersion"] as? String == MCPServer.versions[0])
        #expect(send(#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).answer == nil)
        #expect((send(#"{"jsonrpc":"2.0","id":2,"method":"resources/list"}"#).answer?["error"] as? [String: Any])?["code"] as? Int == -32601)
        #expect((send("not json").answer?["error"] as? [String: Any])?["code"] as? Int == -32700)
    }

    @Test func toolsAreDescribed() throws {
        let answer = try #require(send(#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).answer)
        #expect(JSONSerialization.isValidJSONObject(answer))
        let tools = try #require((answer["result"] as? [String: Any])?["tools"] as? [[String: Any]])
        func hint(_ name: String, _ hint: String) -> Bool? {
            (tools.first { $0["name"] as? String == name }?["annotations"] as? [String: Any])?[hint] as? Bool
        }
        #expect(tools.count == 7)
        #expect(hint("list_cleanable", "readOnlyHint") == true)
        #expect(hint("clean", "readOnlyHint") == false)
        #expect(hint("clean", "destructiveHint") == true)
    }

    @Test func cleaningNeedsAClearYes() {
        #expect(call("clean", #"{"paths":["/a"]}"#).ran == ["clean", "--", "/a"])
        #expect(call("clean", #"{"paths":["/a"],"confirm":false}"#).ran == ["clean", "--", "/a"])
        #expect(call("clean", #"{"paths":["/a"],"confirm":"true"}"#).ran == ["clean", "--", "/a"])
        #expect(call("clean", #"{"paths":["/a","/b"],"confirm":true}"#).ran == ["clean", "--yes", "--", "/a", "/b"])
    }

    @Test func argumentsCannotBecomeOptions() {
        for paths in [#"["--yes"]"#, #"["a"]"#, "[]", #""/a""#, "[1]"] {
            let (answer, ran) = call("clean", #"{"paths":\#(paths)}"#)
            #expect(ran == nil)
            #expect((answer?["result"] as? [String: Any])?["isError"] as? Bool == true)
        }
        #expect(call("explain_path", "{}").ran == nil)
        #expect(call("folder_sizes", #"{"path":"~/x","limit":3}"#).ran == ["folder", "--limit", "3", "--", "~/x"])
        #expect((call("empty_trash", "{}").answer?["error"] as? [String: Any])?["code"] as? Int == -32602)
    }

    @Test func failuresAreToldToTheAgent() {
        let answer = send(#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"put_back"}}"#, succeeds: false).answer
        #expect((answer?["result"] as? [String: Any])?["isError"] as? Bool == true)
    }
}

import Foundation
import Testing
@testable import Ballast

/// The Rust command inside the app's own program: which arguments are its,
/// and the Swift rules' say in what it removes.
@Suite struct RustCommandLineTests {
    private func takes(_ words: String..., rust: Set<RustEngine.Part> = Set(RustEngine.Part.allCases)) -> Bool {
        RustEngine.CommandLine.takes(["/Applications/Ballast.app/Contents/MacOS/Ballast"] + words) { rust.contains($0) }
    }

    @Test func commandsAreTheRustEngines() {
        for word in AgentCommands.names + ["duplicates", "large", "worktrees", "--help", "--version", "--json", "typo"] {
            #expect(takes(word), "\(word)")
        }
    }

    /// The app's own start, the schedulers' lines and the helpers run as root.
    @Test func everythingElseStaysTheApps() {
        #expect(!takes())
        for words in [["--auto-clean"], ["--auto-clean", "--dry-run"], ["--check-space"], ["--index", "full"],
                      ["--fan-control", "auto"], ["--benchmark-scan", "rust"], ["--admin-scan", "/out", "/private/var"],
                      ["-NSDocumentRevisionsDebugMode", "YES"], ["-psn_0_1234"], ["-AppleLanguages", "(en)"]] {
            #expect(!RustEngine.CommandLine.takes(["Ballast"] + words) { _ in true }, "\(words)")
        }
        #expect(takes("--admin-scan", "/out", "/private/var", "--alive=/a", "--owner=501"))
    }

    /// With parts turned off in settings, the commands Swift has are its own.
    @Test func turningTheRustEngineOffGoesBackToSwift() {
        #expect(!takes("list", rust: []) && !takes("clean", rust: [.scan, .reading]))
        #expect(takes("duplicates", rust: []))
    }

    @MainActor @Test func theSwiftRulesHaveTheirSay() throws {
        func judge(_ path: String, _ action: String? = nil) -> Safety {
            RustEngine.CommandLine.judge(path, isDirectory: true, mindsProtection: true, action: action)
        }
        #expect(judge("/System/Library").level == .blocked)
        #expect(judge(NSHomeDirectory() + "/.ssh").level == .blocked)
        let root = NSHomeDirectory() + "/ballast-command-\(UUID())"
        let build = root + "/node_modules"
        try FileManager.default.createDirectory(atPath: build, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(atPath: root) }
        #expect(judge(build).level == .safe)
        #expect(judge(build, #"{"type":"contents"}"#).level == .safe)
        #expect(judge(build, #"{"type":"vacuum","owners":[],"requiresReview":true}"#).level == .caution)
        #expect(judge(build, #"{"type":"uninstall","bundleId":"com.example.app","data":[]}"#).level == .blocked)
        // One this version doesn't know, and no action at all.
        #expect(judge(build, #"{"type":"leftovers","id":"x"}"#).level == .blocked)
        #expect(judge(build, "{").level == .blocked)
    }
}

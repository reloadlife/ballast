import BallastCore
import Foundation

let arguments = CommandLine.arguments

// For people and agents: `Ballast status`, `duplicates`, `clean`, `mcp`…
if RustEngine.CommandLine.takes(arguments) {
    exit(RustEngine.CommandLine.main())
}

// The same binary doubles as the privileged scanner: AdminScan relaunches it
// as root with `--admin-scan <output> <paths…>`.
if arguments.count >= 3, arguments[1] == AdminScan.flag {
    exit(AdminScan.main(output: arguments[2], paths: Array(arguments.dropFirst(3))))
}

// Privileged AppleSMC fan control: `Ballast --fan-control auto|set|set-all …`.
if arguments.count >= 3, arguments[1] == FanController.flag {
    exit(FanController.main(arguments: Array(arguments.dropFirst(2))))
}

if arguments.count >= 2, arguments[1] == ScanBenchmark.flag {
    exit(ScanBenchmark.main(Array(arguments.dropFirst(2))))
}

// Headless index maintenance: `Ballast --index full|update`.
if arguments.count == 3, arguments[1] == "--index" {
    let report: StatusHandler = { status in
        let walk = status.walk.map { " \($0.dirs) dirs \($0.bytes.formatted(.byteCount(style: .file)))" } ?? ""
        FileHandle.standardError.write(Data("\r\(status.title)\(walk)\u{1B}[K".utf8))
    }
    let start = Date.now
    do {
        guard ["full", "update"].contains(arguments[2]) else { throw IndexError(message: "expected full or update") }
        try AgentCommands.updateIndex(full: arguments[2] == "full", report: report)
        print("\ndone in \(Int(Date.now.timeIntervalSince(start)))s")
        exit(0)
    } catch {
        print("\nfailed: \(error.localizedDescription)")
        exit(1)
    }
}

// The Swift engine's commands, while part of the Rust one is turned off.
if arguments.count >= 2, AgentCommands.names.contains(arguments[1]) {
    exit(AgentCommands.main(Array(arguments.dropFirst())))
}

// Daily background run (installed as a LaunchAgent from Settings):
// `Ballast --auto-clean [--dry-run]`.
if arguments.count >= 2, arguments[1] == "--auto-clean" {
    let dryRun = arguments.contains("--dry-run")
    let stamp = Date.now.formatted(date: .abbreviated, time: .shortened)
    do {
        let run = try AutoClean.run(dryRun: dryRun, apps: AppInventory.current())
        if !dryRun {
            StatusSnapshot.rebuild()
            StatusSnapshot.waitForWidgetReload()
        }
        // Queued only, if the user shares usage data: the command line never
        // goes online, and the app sends it next time it runs.
        if let event = TelemetryEvent.autoClean(run, settings: AutoCleanSettings.load(), source: .autoClean) {
            Telemetry.commandLine.record(event)
        }
        print("\(stamp) auto-clean\(dryRun ? " (dry run)" : ""): \(run.cleaned.count) folders, \(run.cleanedBytes.formatted(.byteCount(style: .file))); \(run.skipped) not eligible")
        for entry in run.entries {
            print("  \(entry.error == nil ? "✓" : "–") \(entry.kind.title): \(entry.path)\(entry.error.map { " (\($0))" } ?? "")")
        }
        if !dryRun, !run.cleaned.isEmpty {
            Notify.post(
                title: "Ballast cleaned \(run.cleaned.count) build folder\(run.cleaned.count == 1 ? "" : "s")",
                body: run.freed > 0 ? "\(run.freed.formatted(.byteCount(style: .file))) freed." : "Moved to the Trash."
            )
        }
        exit(0)
    } catch {
        print("\(stamp) auto-clean failed: \(error)")
        exit(1)
    }
}

// Hourly background check (installed as a LaunchAgent while the low-space
// alert is on): `Ballast --check-space`. Reads free space only, no scan.
if arguments.count == 2, arguments[1] == "--check-space" {
    guard let snapshot = StatusSnapshot.refreshVolume() else {
        print("check-space: couldn't read the volume")
        exit(1)
    }
    StatusSnapshot.waitForWidgetReload()
    let preferences = Preferences.load()
    let notified = LowSpace.check(snapshot, preferences: preferences)
    // Quiet unless something happened: this runs every hour.
    if notified {
        let stamp = Date.now.formatted(date: .abbreviated, time: .shortened)
        print("\(stamp) check-space: \(snapshot.freeBytes.formatted(.byteCount(style: .file))) free, below \(preferences.lowSpaceThresholdGB) GB; notified")
    }
    exit(0)
}

BallastApp.main()

import Foundation
import Testing
@testable import Ballast

@Suite struct SystemMonitorTests {
    @Test func cpuDeltaComputesPerCoreAndAggregateUtilization() {
        let prev = [
            SystemMath.CoreTicks(user: 100, system: 50, idle: 850, nice: 0),
            SystemMath.CoreTicks(user: 200, system: 100, idle: 700, nice: 0),
        ]
        let curr = [
            SystemMath.CoreTicks(user: 150, system: 75, idle: 875, nice: 0), // +50u, +25s, +25i = 75% busy
            SystemMath.CoreTicks(user: 210, system: 115, idle: 775, nice: 0), // +10u, +15s, +75i = 25% busy
        ]
        let delta = SystemMath.cpuDelta(previous: prev, current: curr)
        #expect(delta.perCore.count == 2)
        #expect(abs(delta.perCore[0] - 0.75) < 0.001)
        #expect(abs(delta.perCore[1] - 0.25) < 0.001)
        #expect(abs(delta.total - 0.50) < 0.001)
        #expect(abs(delta.user - 0.30) < 0.001)
        #expect(abs(delta.system - 0.20) < 0.001)
        #expect(abs(delta.idle - 0.50) < 0.001)
    }

    @Test func cpuDeltaHandlesCounterWrapAndEmptyInput() {
        let empty = SystemMath.cpuDelta(previous: [], current: [])
        #expect(empty.total == 0 && empty.idle == 1 && empty.perCore.isEmpty)

        let prev = [SystemMath.CoreTicks(user: UInt32.max - 10, system: 0, idle: 0, nice: 0)]
        let curr = [SystemMath.CoreTicks(user: 9, system: 20, idle: 60, nice: 0)] // +20u, +20s, +60i
        let delta = SystemMath.cpuDelta(previous: prev, current: curr)
        #expect(abs(delta.total - 0.40) < 0.001)
    }

    @Test func rateHandlesNormalAndResetCounters() {
        #expect(SystemMath.rate(previous: 1_000, current: 6_000, elapsed: 2.0) == 2_500)
        // Counter reset / wrap back to smaller value returns 0 safely.
        #expect(SystemMath.rate(previous: 6_000, current: 1_000, elapsed: 2.0) == 0)
        // Too-short elapsed interval avoids spikes.
        #expect(SystemMath.rate(previous: 0, current: 100_000, elapsed: 0.01) == 0)
    }

    @Test func rateFormattingIsReadableAndCompact() {
        #expect(RateText.bytesPerSecond(0) == "0 B/s")
        #expect(RateText.bytesPerSecond(512) == "512 B/s")
        #expect(RateText.bytesPerSecond(12_500) == "12.5 KB/s")
        #expect(RateText.bytesPerSecond(4_200_000) == "4.2 MB/s")
        #expect(RateText.bytesPerSecond(1_500_000_000) == "1.50 GB/s")

        #expect(RateText.compactRate(0) == "0K")
        #expect(RateText.compactRate(24_000) == "24K")
        #expect(RateText.compactRate(3_400_000) == "3.4M")
        #expect(RateText.compactRate(1_200_000_000) == "1.2G")
    }

    @Test func uptimeFormattingCoversMinutesHoursAndDays() {
        #expect(RateText.uptime(60 * 41) == "41m")
        #expect(RateText.uptime(60 * (5 * 60 + 22)) == "5h 22m")
        #expect(RateText.uptime(60 * (3 * 24 * 60 + 14 * 60 + 5)) == "3d 14h")
    }

    @Test func memoryPressureMapsKernelLevels() {
        #expect(MemoryPressureLevel(rawLevel: 1) == .normal)
        #expect(MemoryPressureLevel(rawLevel: 2) == .warning)
        #expect(MemoryPressureLevel(rawLevel: 4) == .critical)
    }

    @Test func monitorPreferencesDecodeBackwardCompatibly() throws {
        let legacy = try JSONDecoder().decode(Preferences.self, from: Data(#"{"showMenuBarItem": true}"#.utf8))
        #expect(legacy.menuBarShowsCPU == true)
        #expect(legacy.menuBarShowsMemory == true)
        #expect(legacy.menuBarShowsNetwork == false)
        #expect(legacy.menuBarHoverOpens == true)
        #expect(legacy.menuBarShowsFreeSpace == false)
    }

    @Test func monitorDeepLinkResolvesToMonitorPane() {
        #expect(Pane(link: URL(string: "ballast://monitor")!) == .monitor)
    }

    @Test func codeSignaturePreservationFlagIsTruthful() {
        #expect(Access.CodeSignature.developerID(teamID: "64P2KSLV35").preservesPermissionsAcrossUpdates)
        #expect(Access.CodeSignature.development(teamID: "64P2KSLV35").preservesPermissionsAcrossUpdates)
        #expect(!Access.CodeSignature.adHoc.preservesPermissionsAcrossUpdates)
        #expect(!Access.CodeSignature.unsigned.preservesPermissionsAcrossUpdates)
    }

    @Test func firstCommandTokenUnquotesQuotedPathsWithSpaces() {
        #expect(Cleaner.firstCommandToken("'/Users/me/My SDK/sdkmanager' --uninstall 'ndk;26'") == "/Users/me/My SDK/sdkmanager")
        #expect(Cleaner.firstCommandToken("\"/opt/local/bin/tool\" --clean") == "/opt/local/bin/tool")
        #expect(Cleaner.firstCommandToken("brew cleanup -s") == "brew")
        #expect(Cleaner.firstCommandToken("'/Users/o'\\''neil/sdkmanager' --uninstall foo") == "/Users/o'neil/sdkmanager")
    }

    @Test func commandActionNeverCoversChildTargets() {
        #expect(!Catalog.covers(
            "/Users/me/Library/Developer/CoreSimulator",
            action: .command("xcrun simctl delete unavailable"),
            "/Users/me/Library/Developer/CoreSimulator/Devices/ABC"
        ))
        #expect(!Catalog.covers(
            "/Users/me/Library/Containers/com.docker.docker",
            action: .command(Catalog.dockerPrune),
            "/Users/me/Library/Containers/com.docker.docker/unused-images"
        ))
    }

    @Test func commandRespectsProtectedSubfoldersAndRunningSimulator() {
        let protected = ["/Users/me/Library/Developer/CoreSimulator/Devices/KeepMe"]
        let item = PlanItem.assess(
            name: "Simulator devices",
            path: "/Users/me/Library/Developer/CoreSimulator",
            bytes: 1_000_000,
            action: .command("xcrun simctl delete unavailable"),
            isDirectory: true,
            apps: AppInventory(running: [], installed: []),
            protected: protected
        )
        #expect(item.safety.level == .blocked)

        let sim = RunningApp(name: "Simulator", bundleID: "com.apple.iphonesimulator", pid: 42, bundlePath: "/Applications/Xcode.app")
        let erase = PlanItem.assess(
            name: "Erase simulator",
            path: "/Users/me/Library/Developer/CoreSimulator/Devices/ABC",
            bytes: 1_000_000,
            action: .command("xcrun simctl erase ABC"),
            isDirectory: true,
            apps: AppInventory(running: [sim], installed: []),
            protected: []
        )
        #expect(erase.safety.level == .quitFirst)
    }

    @Test func systemDataPhaseTreatsOpenDeletedFilesAsLoaded() {
        let report = SystemDataReport(
            onDisk: [],
            hidden: [],
            snapshots: [],
            purgeable: 0,
            openDeleted: [OpenDeletedProcess(pid: 123, processName: "node", bytes: 200 << 20, fileCount: 2)],
            total: 200 << 20
        )
        #expect(SystemDataPhase.after(report: report, hasIndex: true) == .loaded)
    }

    @Test func enclosingAppBundleGroupsHelperProcesses() {
        #expect(SystemMath.enclosingAppBundle(
            for: "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer)"
        ) == "/Applications/Google Chrome.app")
        #expect(SystemMath.enclosingAppBundle(for: "/usr/local/bin/node") == nil)
    }

    @Test func appGroupingAndCulpritDetectionFlagHeavyApps() {
        let chromeBundle = "/Applications/Google Chrome.app"
        let readings = [
            ProcessReading(pid: 100, name: "Google Chrome", cpuPercent: 18, memoryBytes: 900_000_000, bundlePath: chromeBundle, canTerminate: true),
            ProcessReading(pid: 101, name: "Google Chrome Helper", cpuPercent: 85, memoryBytes: 3_400_000_000, bundlePath: chromeBundle, canTerminate: true),
            ProcessReading(pid: 200, name: "Notes", cpuPercent: 0.4, memoryBytes: 120_000_000, bundlePath: "/System/Applications/Notes.app", canTerminate: true),
        ]
        let groups = SystemMath.groupProcesses(readings, guiAppPIDs: [100, 200])
        #expect(groups.count == 2)
        #expect(groups[0].name == "Google Chrome")
        #expect(groups[0].processCount == 2)
        #expect(abs(groups[0].cpuPercent - 103) < 0.01)
        #expect(groups[0].memoryBytes == 4_300_000_000)

        let mem = MemorySnapshot(total: 16_000_000_000, used: 12_000_000_000, app: 8_000_000_000, wired: 2_000_000_000, compressed: 2_000_000_000, cached: 1_000_000_000, swapUsed: 0, swapTotal: 0, pressure: .normal)
        let culprits = SystemMath.detectCulprits(groups: groups, memory: mem, cpu: .empty, thermal: .nominal)
        #expect(culprits.count == 1)
        #expect(culprits[0].group.name == "Google Chrome")
        #expect(culprits[0].kind == .cpuAndMemory)
    }
}

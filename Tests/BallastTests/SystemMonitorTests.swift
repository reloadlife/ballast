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

        #expect(RateText.memory(0) == "0 MB")
        #expect(RateText.memory(512 * 1024 * 1024) == "512 MB")
        #expect(RateText.memory(16 * 1024 * 1024 * 1024) == "16 GB")
        #expect(RateText.memory(UInt64(13.4 * 1024 * 1024 * 1024)) == "13.4 GB")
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

    @Test func monitorHistoryPersistsDownsamplesAndLogsSpikes() async throws {
        let dir = FileManager.default.temporaryDirectory.appending(path: "ballast-history-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let dbPath = dir.appending(path: "monitor-history.sqlite").path
        let store = MonitorHistoryStore(path: dbPath)

        let base = Date(timeIntervalSince1970: 1_760_000_000)
        let group = AppResourceGroup(
            id: "/Applications/Xcode.app", name: "Xcode", bundlePath: "/Applications/Xcode.app",
            primaryPID: 42, pids: [42], cpuPercent: 145, memoryBytes: 5_000_000_000, canTerminate: true, isGUIApp: true
        )
        let culprit = SystemCulprit(group: group, severity: .critical, kind: .cpuHog, summary: "145% CPU")

        for i in 0..<10 {
            let ts = base.addingTimeInterval(Double(i * 30))
            let snap = SystemSnapshot(
                timestamp: ts,
                cpu: CPUSnapshot(total: 0.2 + Double(i) * 0.05, user: 0.15, system: 0.05, idle: 0.8, perCore: [0.5], loadAverage: [3.2], performanceCores: 1, efficiencyCores: 0),
                memory: MemorySnapshot(total: 16 * 1024 * 1024 * 1024, used: 10 * 1024 * 1024 * 1024, app: 6 * 1024 * 1024 * 1024, wired: 2 * 1024 * 1024 * 1024, compressed: 2 * 1024 * 1024 * 1024, cached: 1024 * 1024 * 1024, swapUsed: 0, swapTotal: 0, pressure: .normal),
                network: NetworkSnapshot(downloadBytesPerSec: 120_000, uploadBytesPerSec: 40_000, interfaceName: "en0", ipAddress: "10.0.0.2"),
                diskIO: DiskIOSnapshot(readBytesPerSec: 500_000, writeBytesPerSec: 100_000),
                battery: BatterySnapshot(percent: 82, isCharging: false, isPluggedIn: false, timeRemainingMinutes: 240),
                thermalState: .nominal,
                uptime: 3600,
                appGroups: [group],
                culprits: i == 5 ? [culprit] : []
            )
            await store.record(snap, minInterval: 10)
        }

        let now = base.addingTimeInterval(350)
        let loaded = await store.points(in: .m15, maxPoints: 100, now: now)
        #expect(loaded.count == 10)
        #expect(loaded[5].topApp == "Xcode")
        #expect(loaded[0].batteryPercent == 82)

        let downsampled = await store.points(in: .m15, maxPoints: 4, now: now)
        #expect(downsampled.count == 4)

        let events = await store.events(in: .m15, now: now)
        #expect(events.count == 1)
        #expect(events[0].appName == "Xcode")
        #expect(events[0].severity == .critical)

        await store.clearAll()
        #expect(await store.points(in: .d7, now: now).isEmpty)
        #expect(await store.events(in: .d7, now: now).isEmpty)
    }

    @Test func smcDecodingEncodingAndFanCommandsRoundTrip() {
        // Float32 (Apple Silicon)
        let fltBytes = SMCClient.encodeFanRPM(4800.0, dataType: "flt ")
        #expect(abs((SMCClient.decodeNumeric(type: "flt ", bytes: fltBytes) ?? 0) - 4800.0) < 0.1)

        // fpe2 (Intel fixed-point 14.2)
        let fpe2Bytes = SMCClient.encodeFanRPM(3200.0, dataType: "fpe2")
        #expect(abs((SMCClient.decodeNumeric(type: "fpe2", bytes: fpe2Bytes) ?? 0) - 3200.0) < 0.5)

        // sp78 signed 7.8 temperature (e.g. 64.5 °C = 0x4080)
        #expect(abs((SMCClient.decodeNumeric(type: "sp78", bytes: [0x40, 0x80]) ?? 0) - 64.5) < 0.01)

        // Fan presets map cleanly into fan operating range
        let fan = FanReading(index: 0, name: "Left Fan", actualRPM: 2400, minRPM: 2000, maxRPM: 6000, targetRPM: 2400, isManual: false)
        #expect(FanPreset.auto.targetRPM(for: fan) == nil)
        #expect(FanPreset.quiet.targetRPM(for: fan) == 3000)
        #expect(FanPreset.fullBlast.targetRPM(for: fan) == 6000)

        // Privileged CLI argument round-trip
        for cmd in [FanController.Command.auto, .set(fanIndex: 1, rpm: 4500), .setAll(rpm: 5200)] {
            #expect(FanController.Command(arguments: cmd.cliArguments) == cmd)
        }
        #expect(FanController.Command(arguments: ["bogus"]) == nil)
    }

    @Test func multiEcosystemVulnerabilityParsersReadNpmPyPICargoGoAndRuby() throws {
        let dir = FileManager.default.temporaryDirectory.appending(path: "ballast-vuln-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)

        let pkgLock = dir.appending(path: "package-lock.json")
        try Data(#"{"packages":{"node_modules/lodash":{"version":"4.17.20"},"node_modules/@scope/pkg":{"version":"1.2.3"}}}"#.utf8).write(to: pkgLock)

        let reqs = dir.appending(path: "requirements.txt")
        try Data("requests==2.31.0\n# comment\nurllib3[socks]==1.26.5 ; python_version >= '3.8'\n".utf8).write(to: reqs)

        let cargoLock = dir.appending(path: "Cargo.lock")
        try Data("[[package]]\nname = \"serde\"\nversion = \"1.0.200\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n".utf8).write(to: cargoLock)

        let goMod = dir.appending(path: "go.mod")
        try Data("module example.com/app\n\nrequire (\n\tgolang.org/x/net v0.17.0 // indirect\n)\n".utf8).write(to: goMod)

        let gemLock = dir.appending(path: "Gemfile.lock")
        try Data("GEM\n  specs:\n    rack (2.2.8)\n      dep (>= 1.0)\n".utf8).write(to: gemLock)

        var found = Set<VulnerabilityPackage>()
        VulnerabilityInventory.parsePackageLock(pkgLock.path, project: "web", into: &found)
        VulnerabilityInventory.parseRequirementsTxt(reqs.path, project: "py", into: &found)
        VulnerabilityInventory.parseCargoLock(cargoLock.path, project: "rs", into: &found)
        VulnerabilityInventory.parseGoMod(goMod.path, project: "go", into: &found)
        VulnerabilityInventory.parseGemfileLock(gemLock.path, project: "rb", into: &found)

        #expect(found.contains(VulnerabilityPackage(name: "lodash", version: "4.17.20", ecosystem: .npm)))
        #expect(found.contains(VulnerabilityPackage(name: "@scope/pkg", version: "1.2.3", ecosystem: .npm)))
        #expect(found.contains(VulnerabilityPackage(name: "requests", version: "2.31.0", ecosystem: .pypi)))
        #expect(found.contains(VulnerabilityPackage(name: "urllib3", version: "1.26.5", ecosystem: .pypi)))
        #expect(found.contains(VulnerabilityPackage(name: "serde", version: "1.0.200", ecosystem: .cargo)))
        #expect(found.contains(VulnerabilityPackage(name: "golang.org/x/net", version: "0.17.0", ecosystem: .go)))
        #expect(found.contains(VulnerabilityPackage(name: "rack", version: "2.2.8", ecosystem: .rubygems)))
    }

    @Test func systemAlertEngineRequiresSustainedStreakAndRespectsCooldown() {
        var engine = SystemAlertEngine()
        var prefs = Preferences()
        prefs.highCPUAlert = true
        prefs.highCPUThreshold = 85
        prefs.highTempAlert = true
        prefs.highTempThresholdC = 90

        let group = AppResourceGroup(
            id: "/Applications/Chrome.app", name: "Chrome", bundlePath: nil,
            primaryPID: 10, pids: [10], cpuPercent: 180, memoryBytes: 2_000_000_000, canTerminate: true, isGUIApp: true
        )
        let hotSnap = SystemSnapshot(
            cpu: CPUSnapshot(total: 0.94, user: 0.80, system: 0.14, idle: 0.06, perCore: [0.94], loadAverage: [8.0], performanceCores: 1, efficiencyCores: 0),
            thermals: ThermalSnapshot(
                sensors: [ThermalSensorReading(key: "Tp01", label: "CPU", group: .cpu, celsius: 95.0)],
                fans: [FanReading(index: 0, name: "Left Fan", actualRPM: 5800, minRPM: 2000, maxRPM: 6800, targetRPM: 5800, isManual: false)]
            ),
            appGroups: [group]
        )

        let t0 = Date(timeIntervalSince1970: 1_760_000_000)
        // First two samples don't alert (avoids transient burst spam)
        #expect(engine.evaluate(snapshot: hotSnap, preferences: prefs, now: t0).isEmpty)
        #expect(engine.evaluate(snapshot: hotSnap, preferences: prefs, now: t0.addingTimeInterval(2)).isEmpty)

        // Third consecutive sample fires CPU + Thermal alerts naming Chrome
        let fired = engine.evaluate(snapshot: hotSnap, preferences: prefs, now: t0.addingTimeInterval(4))
        #expect(fired.count == 2)
        #expect(fired.contains { $0.category == .cpu && $0.body.contains("Chrome") })
        #expect(fired.contains { $0.category == .thermal && $0.title.contains("95°C") })

        // Within cooldown window, nothing repeats
        #expect(engine.evaluate(snapshot: hotSnap, preferences: prefs, now: t0.addingTimeInterval(60)).isEmpty)

        // After cooldown elapses, alerts can fire again
        let again = engine.evaluate(snapshot: hotSnap, preferences: prefs, now: t0.addingTimeInterval(16 * 60))
        #expect(again.count == 2)
    }
}

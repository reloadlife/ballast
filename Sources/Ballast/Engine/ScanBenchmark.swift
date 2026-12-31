import Darwin
import Foundation

/// Development only: `Ballast --benchmark-scan swift|rust <folder> <index>`
/// scans a folder into an index of its own and prints what it took as JSON.
/// One scan per process, so the peak memory is that scan's.
/// scripts/benchmark-scan.py runs it.
enum ScanBenchmark {
    static let flag = "--benchmark-scan"

    private struct Figures: Encodable {
        let folders: Int
        let files, bytes: Int64
        let seconds, processorSeconds: Double
        let peakMemory, bytesWritten: UInt64
    }

    static func main(_ arguments: [String]) -> Int32 {
        guard arguments.count == 3, ["swift", "rust"].contains(arguments[0]) else {
            FileHandle.standardError.write(Data("usage: \(flag) swift|rust <folder> <index>\n".utf8))
            return 2
        }
        let (engine, root, index) = (arguments[0] == "rust" ? EngineChoice.rust : .swift, arguments[1], arguments[2])
        do {
            var st = stat()
            guard lstat(root, &st) == 0 else { throw IndexError(message: "can't read \(root)") }
            let target = IndexTarget(index: index, root: root, device: st.st_dev, volume: root == Paths.volumeRoot ? nil : MountedVolume(
                uuid: try URL(fileURLWithPath: root).resourceValues(forKeys: [.volumeUUIDStringKey]).volumeUUIDString ?? "",
                name: "Benchmark", path: root, format: "APFS", isReadOnly: false, isJournaled: true, isRemovable: false,
                total: 0, free: 0, device: st.st_dev))
            let start = ContinuousClock.now
            let folders = try ScanEngine.fullScan(target, report: { _ in }, cancel: CancelFlag(), engine: engine)
            let seconds = (ContinuousClock.now - start) / .seconds(1)

            var usage = rusage_info_v4()
            _ = withUnsafeMutablePointer(to: &usage) { pointer in
                pointer.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
                    proc_pid_rusage(getpid(), RUSAGE_INFO_V4, $0)
                }
            }
            var times = rusage()
            getrusage(RUSAGE_SELF, &times)
            func inSeconds(_ time: timeval) -> Double { Double(time.tv_sec) + Double(time.tv_usec) / 1e6 }
            let top = try IndexDB(path: index, mode: .read).root()
            let figures = Figures(
                folders: folders, files: top?.files ?? 0, bytes: top?.total ?? 0, seconds: seconds,
                processorSeconds: inSeconds(times.ru_utime) + inSeconds(times.ru_stime),
                peakMemory: usage.ri_lifetime_max_phys_footprint, bytesWritten: usage.ri_diskio_byteswritten)
            print(String(decoding: try JSONEncoder().encode(figures), as: UTF8.self))
            return 0
        } catch {
            FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
            return 1
        }
    }
}

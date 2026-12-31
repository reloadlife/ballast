import Darwin
import Foundation
import os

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
        let indexSize: Int64
        /// Seconds, bytes written and memory by the last report of folders being
        /// measured, and by when every row was in. Rust measures first and
        /// writes the rows after; Swift does both at once. The rest is
        /// indexes, the checkpoint and reaching the disk.
        let walk, rows: Mark
    }

    private struct Mark: Encodable, Sendable {
        var seconds = 0.0
        var bytesWritten: UInt64 = 0
        /// Memory at that moment, and the most until then.
        var memory: UInt64 = 0
        var peakMemory: UInt64 = 0
    }

    private static func usage() -> rusage_info_v4 {
        var usage = rusage_info_v4()
        _ = withUnsafeMutablePointer(to: &usage) { pointer in
            pointer.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
                proc_pid_rusage(getpid(), RUSAGE_INFO_V4, $0)
            }
        }
        return usage
    }

    static func main(_ arguments: [String]) -> Int32 {
        guard arguments.count == 3, ["swift", "rust"].contains(arguments[0]) else {
            FileHandle.standardError.write(Data("usage: \(flag) swift|rust <folder> <index>\n".utf8))
            return 2
        }
        let (engine, root, file) = (arguments[0] == "rust" ? EngineChoice.rust : .swift, arguments[1], arguments[2])
        do {
            var st = stat()
            guard lstat(root, &st) == 0 else { throw IndexError(message: "can't read \(root)") }
            let target = IndexTarget(index: file, root: root, device: st.st_dev, volume: root == Paths.volumeRoot ? nil : MountedVolume(
                uuid: try URL(fileURLWithPath: root).resourceValues(forKeys: [.volumeUUIDStringKey]).volumeUUIDString ?? "",
                name: "Benchmark", path: root, format: "APFS", isReadOnly: false, isJournaled: true, isRemovable: false,
                total: 0, free: 0, device: st.st_dev))
            let start = ContinuousClock.now
            let marks = OSAllocatedUnfairLock(initialState: (walk: Mark(), rows: Mark()))
            let report: StatusHandler = { status in
                let used = usage()
                let mark = Mark(
                    seconds: (ContinuousClock.now - start) / .seconds(1), bytesWritten: used.ri_diskio_byteswritten,
                    memory: used.ri_phys_footprint, peakMemory: used.ri_lifetime_max_phys_footprint)
                marks.withLock { if status.walk == nil { $0.rows = mark } else { $0.walk = mark } }
            }
            let folders = try ScanEngine.fullScan(target, report: report, cancel: CancelFlag(), engine: engine)
            let seconds = (ContinuousClock.now - start) / .seconds(1)

            let used = usage()
            let (walk, rows) = marks.withLock { $0 }
            var index = stat()
            lstat(target.index, &index)
            var times = rusage()
            getrusage(RUSAGE_SELF, &times)
            func inSeconds(_ time: timeval) -> Double { Double(time.tv_sec) + Double(time.tv_usec) / 1e6 }
            let top = try IndexDB(path: file, mode: .read).root()
            let figures = Figures(
                folders: folders, files: top?.files ?? 0, bytes: top?.total ?? 0, seconds: seconds,
                processorSeconds: inSeconds(times.ru_utime) + inSeconds(times.ru_stime),
                peakMemory: used.ri_lifetime_max_phys_footprint, bytesWritten: used.ri_diskio_byteswritten,
                indexSize: Int64(index.st_size), walk: walk, rows: rows)
            print(String(decoding: try JSONEncoder().encode(figures), as: UTF8.self))
            return 0
        } catch {
            FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
            return 1
        }
    }
}

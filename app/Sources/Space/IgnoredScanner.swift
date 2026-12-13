import Foundation
import os
import TadpoleCore
import TadpoleUI

/// Measured facts about one ignored directory. `logicalBytes` is the sum of file sizes;
/// `allocatedBytes` is what the disk reserves (blocks), shared blocks included in full.
/// Neither is what removing the directory would free.
public struct DirectoryStats: Equatable, Sendable {
    public let files: Int
    public let logicalBytes: Int
    public let allocatedBytes: Int
    public let hardLinkedFiles: Int
    /// A limit or a failed read makes these counts lower bounds.
    public let truncated: Bool
    let hadReadFailure: Bool

    public init(
        files: Int, logicalBytes: Int, allocatedBytes: Int, hardLinkedFiles: Int,
        truncated: Bool, hadReadFailure: Bool = false
    ) {
        self.files = files
        self.logicalBytes = logicalBytes
        self.allocatedBytes = allocatedBytes
        self.hardLinkedFiles = hardLinkedFiles
        self.truncated = truncated || hadReadFailure
        self.hadReadFailure = hadReadFailure
    }

    public var linkEvidence: LinkEvidence { .from(files: files, hardLinked: hardLinkedFiles) }
}

public struct IgnoredDirectory: Equatable, Sendable, Identifiable {
    /// Path relative to the worktree root, no trailing slash.
    public let name: String
    /// Nil when the scan ran out of budget before reaching this directory.
    public let stats: DirectoryStats?
    public var id: String { name }

    public init(name: String, stats: DirectoryStats?) {
        self.name = name
        self.stats = stats
    }
}

public struct IgnoredScan: Equatable, Sendable {
    public let directories: [IgnoredDirectory]
    /// Ignored files that sit outside any fully ignored directory.
    public let looseFiles: DirectoryStats?
    public let packageManagers: [PackageManager]
    /// What the build-output advice depends on (BO-6). Empty unless the scanner filled it.
    public let build: BuildEvidence
    /// Set when Git could not list ignored paths. Nothing else is trustworthy then.
    public let unavailableReason: String?

    public init(
        directories: [IgnoredDirectory], looseFiles: DirectoryStats?,
        packageManagers: [PackageManager], build: BuildEvidence = BuildEvidence(), unavailableReason: String? = nil
    ) {
        self.directories = directories
        self.looseFiles = looseFiles
        self.packageManagers = packageManagers
        self.build = build
        self.unavailableReason = unavailableReason
    }

    public static func unavailable(_ reason: String) -> IgnoredScan {
        IgnoredScan(directories: [], looseFiles: nil, packageManagers: [], unavailableReason: reason)
    }

    /// True when every number is a full count.
    public var isComplete: Bool {
        unavailableReason == nil && directories.allSatisfy { $0.stats != nil && $0.stats?.truncated == false }
            && looseFiles?.truncated != true
    }
}

public struct ScanLimits: Equatable, Sendable {
    public var maxEntries: Int
    public var maxSeconds: Double
    public init(maxEntries: Int = 400_000, maxSeconds: Double = 20) {
        self.maxEntries = maxEntries
        self.maxSeconds = maxSeconds
    }
}

/// Lists what Git ignores in one worktree. Directories end in "/".
public protocol IgnoredPathLister: Sendable {
    func ignoredPaths(worktreePath: String) throws -> [String]
}

public protocol IgnoredScanner: Sendable {
    func scan(worktreePath: String) async -> IgnoredScan
}

/// Asks plain Git (`ls-files --others --ignored --exclude-standard --directory`), so the
/// answer is Git's own definition of "ignored". Read only: it never writes to the worktree.
public struct GitIgnoredPathLister: IgnoredPathLister {
    public struct Failure: Error, CustomStringConvertible {
        public let description: String
    }

    let timeoutSeconds: Double
    /// The program and its leading arguments; the Git arguments follow. Tests give it a fake script.
    let launch: [String]
    public init(timeoutSeconds: Double = 30) { self.init(timeoutSeconds: timeoutSeconds, launch: ["/usr/bin/env", "git"]) }
    init(timeoutSeconds: Double, launch: [String]) {
        self.timeoutSeconds = timeoutSeconds
        self.launch = launch
    }

    public func ignoredPaths(worktreePath: String) throws -> [String] {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: launch[0])
        process.arguments = Array(launch.dropFirst()) + [
            "-C", worktreePath, "ls-files", "--others", "--ignored", "--exclude-standard",
            "--directory", "--no-empty-directory", "-z",
        ]
        var env = ProcessInfo.processInfo.environment
        env["GIT_OPTIONAL_LOCKS"] = "0"
        process.environment = env
        let out = Pipe()
        let err = Pipe()
        process.standardOutput = out
        process.standardError = err
        process.standardInput = FileHandle.nullDevice
        do { try process.run() } catch { throw Failure(description: "Git could not be started: \(error.localizedDescription)") }
        let killer = DispatchWorkItem { if process.isRunning { process.terminate() } }
        DispatchQueue.global().asyncAfter(deadline: .now() + timeoutSeconds, execute: killer)
        // Both pipes are read at once: Git can fill the error pipe (64 KiB) before it ends its answer, and then it waits
        // for a reader that is still waiting for the answer (swift-audit B3, U).
        let errRead = DispatchGroup()
        let errBox = OSAllocatedUnfairLock(initialState: Data())
        let errHandle = err.fileHandleForReading
        DispatchQueue.global(qos: .utility).async(group: errRead) {
            let data = errHandle.readDataToEndOfFile()
            errBox.withLock { $0 = data }
        }
        let data = out.fileHandleForReading.readDataToEndOfFile()
        errRead.wait()
        let errData = errBox.withLock { $0 }
        process.waitUntilExit()
        killer.cancel()
        guard process.terminationStatus == 0 else {
            let text = String(decoding: errData, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            throw Failure(description: text.isEmpty ? "Git exited with status \(process.terminationStatus)" : text)
        }
        return data.split(separator: 0).map { String(decoding: $0, as: UTF8.self) }
    }
}

/// Walks the ignored directories itself (no following of symbolic links) under a shared
/// budget. A walk that hits the budget says so, and directories it never reached have no
/// numbers at all rather than zeros.
public struct FileSystemIgnoredScanner: IgnoredScanner {
    let lister: IgnoredPathLister
    let limits: ScanLimits
    /// Where the user's `.cargo/config.toml` is looked for, read only (owner decision Q4).
    let homePath: String

    public init(
        lister: IgnoredPathLister = GitIgnoredPathLister(), limits: ScanLimits = ScanLimits(),
        homePath: String = NSHomeDirectory()
    ) {
        self.lister = lister
        self.limits = limits
        self.homePath = homePath
    }

    /// Cancelling the calling task stops the walk within a few hundred entries; the result then reads as a
    /// partial scan. The caller (the Space model) drops a cancelled scan's answer instead of showing it.
    public func scan(worktreePath: String) async -> IgnoredScan {
        let lister = self.lister
        let limits = self.limits
        let home = self.homePath
        // The detached walk does not inherit cancellation, so a flag carries it across.
        // OSAllocatedUnfairLock is Sendable: the lock is what protects the flag.
        let stopped = OSAllocatedUnfairLock(initialState: false)
        return await withTaskCancellationHandler {
            await BlockingWork.run(qos: .utility) {
                Self.scanSync(
                    worktreePath: worktreePath, lister: lister, limits: limits, homePath: home,
                    isCancelled: { stopped.withLock { $0 } })
            }
        } onCancel: {
            stopped.withLock { $0 = true }
        }
    }

    static func scanSync(
        worktreePath: String, lister: IgnoredPathLister, limits: ScanLimits, homePath: String = NSHomeDirectory(),
        isCancelled: @escaping @Sendable () -> Bool = { false }
    ) -> IgnoredScan {
        let paths: [String]
        do { paths = try lister.ignoredPaths(worktreePath: worktreePath) } catch {
            return .unavailable("\(error)")
        }
        var budget = Budget(
            entries: limits.maxEntries, deadline: Date().addingTimeInterval(limits.maxSeconds), isCancelled: isCancelled)
        let root = URL(fileURLWithPath: worktreePath)
        var directories: [IgnoredDirectory] = []
        var loose = Accumulator()
        var looseLimited = false
        for p in paths {
            if p.hasSuffix("/") {
                let name = String(p.dropLast())
                if budget.exhausted {
                    directories.append(IgnoredDirectory(name: name, stats: nil))
                } else {
                    directories.append(IgnoredDirectory(
                        name: name, stats: walk(root.appendingPathComponent(name).path, &budget)))
                }
            } else {
                guard !budget.exhausted, budget.spend() else { looseLimited = true; continue }
                guard let s = lstatInfo(root.appendingPathComponent(p).path) else { loose.hadReadFailure = true; continue }
                loose.add(s)
            }
        }
        directories.sort { ($0.stats?.logicalBytes ?? -1) > ($1.stats?.logicalBytes ?? -1) }
        let looseStats = loose.files > 0 || loose.hadReadFailure || looseLimited ? loose.stats(truncated: looseLimited) : nil
        let seen = evidence(root)
        let build = BuildEvidence.gather(
            worktreePath: worktreePath, rootNames: seen.rootNames,
            directories: directories.map(\.name), homePath: homePath)
        return IgnoredScan(
            directories: directories, looseFiles: looseStats,
            packageManagers: PackageManagerDetector.detect(seen), build: build)
    }

    // MARK: Walking

    struct Budget {
        var entries: Int
        let deadline: Date
        /// True once the person pressed Stop. Read every 256 entries, so a stop is felt within a moment.
        let isCancelled: @Sendable () -> Bool
        private var ticks = 0
        init(entries: Int, deadline: Date, isCancelled: @escaping @Sendable () -> Bool = { false }) {
            self.entries = entries
            self.deadline = deadline
            self.isCancelled = isCancelled
        }
        var exhausted: Bool { entries <= 0 || Date() >= deadline }
        /// One entry used. False when the budget is gone or the scan was stopped.
        mutating func spend() -> Bool {
            if ticks % 256 == 0, isCancelled() { entries = 0 }
            ticks += 1
            if ticks % 512 == 0, Date() >= deadline { entries = 0 }
            guard entries > 0 else { return false }
            entries -= 1
            return true
        }
    }

    struct Accumulator {
        var files = 0, logical = 0, allocated = 0, linked = 0
        var hadReadFailure = false
        mutating func add(_ s: stat) {
            files += 1
            logical += Int(s.st_size)
            allocated += Int(s.st_blocks) * 512
            if s.st_nlink > 1 { linked += 1 }
        }
        func stats(truncated: Bool) -> DirectoryStats {
            DirectoryStats(
                files: files, logicalBytes: logical, allocatedBytes: allocated,
                hardLinkedFiles: linked, truncated: truncated, hadReadFailure: hadReadFailure)
        }
    }

    static func lstatInfo(_ path: String) -> stat? {
        var s = stat()
        return lstat(path, &s) == 0 ? s : nil
    }

    static func walk(_ top: String, _ budget: inout Budget) -> DirectoryStats {
        var acc = Accumulator()
        var stack = [top]
        while let dir = stack.popLast() {
            // A failed read makes the count partial. Only the budget can stop the rest of the walk.
            guard let d = opendir(dir) else { acc.hadReadFailure = true; continue }
            defer { closedir(d) }
            while true {
                errno = 0
                guard let entry = readdir(d) else {
                    if errno != 0 { acc.hadReadFailure = true }
                    break
                }
                let name = withUnsafePointer(to: &entry.pointee.d_name) {
                    $0.withMemoryRebound(to: CChar.self, capacity: Int(NAME_MAX) + 1) { String(cString: $0) }
                }
                if name == "." || name == ".." { continue }
                guard budget.spend() else { return acc.stats(truncated: true) }
                let path = dir + "/" + name
                guard let s = lstatInfo(path) else { acc.hadReadFailure = true; continue }
                if (s.st_mode & S_IFMT) == S_IFDIR { stack.append(path) } else { acc.add(s) }
            }
        }
        return acc.stats(truncated: false)
    }

    static func evidence(_ root: URL) -> PackageManagerEvidence {
        let fm = FileManager.default
        let names = Set((try? fm.contentsOfDirectory(atPath: root.path)) ?? [])
        var head: String?
        if names.contains("yarn.lock"), let h = try? FileHandle(forReadingFrom: root.appendingPathComponent("yarn.lock")) {
            head = String(decoding: h.readData(ofLength: 512), as: UTF8.self)
            try? h.close()
        }
        let nm = root.appendingPathComponent("node_modules")
        return PackageManagerEvidence(
            rootNames: names, yarnLockHead: head,
            hasPnpmStore: fm.fileExists(atPath: nm.appendingPathComponent(".pnpm").path),
            hasNpmHiddenLockfile: fm.fileExists(atPath: nm.appendingPathComponent(".package-lock.json").path))
    }
}

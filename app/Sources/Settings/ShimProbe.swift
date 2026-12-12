import Foundation
import TadpoleCore

/// Where the Tadpole git shim sits on a PATH. The shim only helps when it is the first
/// `git` the program creating a worktree finds.
public enum ShimState: Equatable, Sendable {
    /// The first `git` on PATH is a Tadpole shim, in this directory.
    case first(dir: String)
    /// A shim directory is on PATH but another `git` comes before it.
    case notFirst(shimDir: String, firstGit: String?)
    /// A shim is installed in `dir` (its file, its `git-shim.conf`, a real Git it points at),
    /// but this app's own PATH does not list it. Normal for an app started by launchd or from
    /// the Dock, whose PATH is minimal: a terminal or an agent program has its own.
    case installed(dir: String)
    /// No Tadpole shim directory on PATH and none installed. `firstGit` is the `git` that
    /// would run, if any.
    case notFound(firstGit: String?)
}

public protocol ShimProbe: Sendable {
    func check() -> ShimState
}

/// Reads a PATH string and the disk. A shim directory is one with an executable `git` next
/// to a `git-shim.conf`, the layout `tadpole shim install` writes.
///
/// It sees the PATH of this app, which for a program started from the Dock or by launchd is
/// minimal and differs from a terminal's, so a shim missing from that PATH is not judged
/// missing: the disk is asked too, where `tadpole shim install` puts it
/// (`~/.tadpole/shimbin`). Installed means the shim file, a `git-shim.conf` that pins an
/// absolute `real_git` which exists and is not the shim, as `tadpole doctor` judges it.
public struct PathShimProbe: ShimProbe {
    let path: String
    let home: String

    public init(
        path: String = ProcessInfo.processInfo.environment["PATH"] ?? "",
        home: String = NSHomeDirectory()
    ) {
        self.path = path
        self.home = home
    }

    /// `dir` holds a shim that can work: it is executable, and its config pins a real Git that
    /// exists and is neither the shim nor a copy of it.
    static func isInstalledShim(_ dir: String) -> Bool {
        let fm = FileManager.default
        let shim = dir + "/git"
        guard fm.isExecutableFile(atPath: shim),
            let conf = try? String(contentsOfFile: dir + "/git-shim.conf", encoding: .utf8)
        else { return false }
        var real: String?
        for raw in conf.split(whereSeparator: \.isNewline) {
            let line = raw.trimmingCharacters(in: .whitespaces)
            guard !line.isEmpty, !line.hasPrefix("#"), let eq = line.firstIndex(of: "=") else { continue }
            if line[..<eq].trimmingCharacters(in: .whitespaces) == "real_git" {
                real = line[line.index(after: eq)...].trimmingCharacters(in: .whitespaces)
            }
        }
        guard let real, real.hasPrefix("/"), fm.isExecutableFile(atPath: real) else { return false }
        func id(_ p: String) -> (UInt64, UInt64)? {
            guard let a = try? fm.attributesOfItem(atPath: p),
                let dev = (a[.systemNumber] as? NSNumber)?.uint64Value,
                let ino = (a[.systemFileNumber] as? NSNumber)?.uint64Value
            else { return nil }
            return (dev, ino)
        }
        if let a = id(real), let b = id(shim), a == b { return false }  // the shim itself
        if let x = try? Data(contentsOf: URL(fileURLWithPath: real)),
            let y = try? Data(contentsOf: URL(fileURLWithPath: shim)), x == y
        {
            return false  // a copy of the shim
        }
        return true
    }

    public func check() -> ShimState {
        // A relative or empty entry means "the current directory" to a shell; skip it.
        let dirs = path.split(separator: ":", omittingEmptySubsequences: true)
            .map(String.init).filter { $0.hasPrefix("/") }
        let fm = FileManager.default
        func hasGit(_ d: String) -> Bool { fm.isExecutableFile(atPath: d + "/git") }
        func isShimDir(_ d: String) -> Bool { hasGit(d) && fm.fileExists(atPath: d + "/git-shim.conf") }

        let usual = InstallLayout.shimDirectory(home: home)
        let installed = { Self.isInstalledShim(usual) ? ShimState.installed(dir: usual) : nil }
        guard let firstDir = dirs.first(where: hasGit) else {
            return installed() ?? .notFound(firstGit: nil)
        }
        let firstGit = firstDir + "/git"
        if isShimDir(firstDir) { return .first(dir: firstDir) }
        if let later = dirs.first(where: isShimDir) {
            return .notFirst(shimDir: later, firstGit: firstGit)
        }
        return installed() ?? .notFound(firstGit: firstGit)
    }
}

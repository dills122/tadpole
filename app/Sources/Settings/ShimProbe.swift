import Foundation

/// Where the Tadpole git shim sits on a PATH. The shim only helps when it is the first
/// `git` the program creating a worktree finds.
public enum ShimState: Equatable, Sendable {
    /// The first `git` on PATH is a Tadpole shim, in this directory.
    case first(dir: String)
    /// A shim directory is on PATH but another `git` comes before it.
    case notFirst(shimDir: String, firstGit: String?)
    /// No Tadpole shim directory on PATH. `firstGit` is the `git` that would run, if any.
    case notFound(firstGit: String?)
}

public protocol ShimProbe: Sendable {
    func check() -> ShimState
}

/// Reads a PATH string and the disk. A shim directory is one with an executable `git` next
/// to a `git-shim.conf`, the layout `treepool shim install` writes.
///
/// It sees the PATH of this app, which for a program started from the Dock can differ from
/// a terminal's. The wording around it says so. [unverified in a Dock-launched session]
public struct PathShimProbe: ShimProbe {
    let path: String

    public init(path: String = ProcessInfo.processInfo.environment["PATH"] ?? "") {
        self.path = path
    }

    public func check() -> ShimState {
        // A relative or empty entry means "the current directory" to a shell; skip it.
        let dirs = path.split(separator: ":", omittingEmptySubsequences: true)
            .map(String.init).filter { $0.hasPrefix("/") }
        let fm = FileManager.default
        func hasGit(_ d: String) -> Bool { fm.isExecutableFile(atPath: d + "/git") }
        func isShimDir(_ d: String) -> Bool { hasGit(d) && fm.fileExists(atPath: d + "/git-shim.conf") }

        guard let firstDir = dirs.first(where: hasGit) else { return .notFound(firstGit: nil) }
        let firstGit = firstDir + "/git"
        if isShimDir(firstDir) { return .first(dir: firstDir) }
        if let later = dirs.first(where: isShimDir) {
            return .notFirst(shimDir: later, firstGit: firstGit)
        }
        return .notFound(firstGit: firstGit)
    }
}

import Foundation

/// A JavaScript package manager, named from files in the worktree. Only the managers the
/// node-deps spike measured are told apart (docs/gates/evidence/node-deps-spike.md).
public enum PackageManager: String, Sendable, Equatable, CaseIterable {
    case npm
    case yarnClassic
    /// A yarn lockfile that is not the classic format. Not measured; no advice is given.
    case yarnOther
    case pnpm
    case bun

    public var displayName: String {
        switch self {
        case .npm: return "npm"
        case .yarnClassic: return "yarn classic"
        case .yarnOther: return "yarn (not classic)"
        case .pnpm: return "pnpm"
        case .bun: return "bun"
        }
    }
}

/// What the scanner saw. Plain facts, so detection is a pure function.
public struct PackageManagerEvidence: Equatable, Sendable {
    /// File and folder names directly under the worktree root.
    public var rootNames: Set<String>
    /// The first lines of `yarn.lock`, when it exists.
    public var yarnLockHead: String?
    /// `node_modules/.pnpm` exists.
    public var hasPnpmStore: Bool
    /// `node_modules/.package-lock.json` exists (npm writes it).
    public var hasNpmHiddenLockfile: Bool

    public init(
        rootNames: Set<String> = [], yarnLockHead: String? = nil,
        hasPnpmStore: Bool = false, hasNpmHiddenLockfile: Bool = false
    ) {
        self.rootNames = rootNames
        self.yarnLockHead = yarnLockHead
        self.hasPnpmStore = hasPnpmStore
        self.hasNpmHiddenLockfile = hasNpmHiddenLockfile
    }
}

public enum PackageManagerDetector {
    /// Every manager the evidence points at, in a fixed order. More than one means the
    /// tree has more than one lockfile; the caller says it cannot tell which one installed.
    public static func detect(_ e: PackageManagerEvidence) -> [PackageManager] {
        var found: [PackageManager] = []
        if e.rootNames.contains("package-lock.json") || e.rootNames.contains("npm-shrinkwrap.json")
            || e.hasNpmHiddenLockfile {
            found.append(.npm)
        }
        if e.rootNames.contains("yarn.lock") {
            let head = e.yarnLockHead ?? ""
            found.append(head.contains("__metadata:") ? .yarnOther
                : head.contains("yarn lockfile v1") ? .yarnClassic : .yarnOther)
        }
        if e.rootNames.contains("pnpm-lock.yaml") || e.hasPnpmStore { found.append(.pnpm) }
        if e.rootNames.contains("bun.lock") || e.rootNames.contains("bun.lockb") { found.append(.bun) }
        return found
    }
}

/// What the link counts of a directory's files say about how it was filled. Hard links
/// are visible from `st_nlink`. A clone is not: it looks like a plain copy from here, so
/// "no hard links" never claims a copy was made.
public enum LinkEvidence: Equatable, Sendable {
    case noFiles
    case hardLinks
    case someHardLinks
    case noHardLinks

    public static func from(files: Int, hardLinked: Int) -> LinkEvidence {
        if files <= 0 { return .noFiles }
        if hardLinked <= 0 { return .noHardLinks }
        return hardLinked * 2 >= files ? .hardLinks : .someHardLinks
    }
}

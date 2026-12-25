import Foundation

// BO-6 (docs/design/build-output-adapters.md 6.3): text-only build-output advice.
//
// Nothing here writes anything, spawns a process, or changes a setting (owner decisions
// Q4, Q8, Q9 of 2026-12-08). The one warning that is on today reads two Cargo config keys,
// read only. Advice for the other ecosystems is built and tested but stays off behind
// `BuildAdviceGate` until its BO-7 measurement passes; a later small change flips one flag.
// Python has passed (P-1) and is on.

// MARK: - The two Cargo keys

/// `build.target-dir` and `build.build-dir`, the only two keys read from a Cargo config.
public struct CargoBuildKeys: Equatable, Sendable {
    public var targetDir: String?
    public var buildDir: String?
    public init(targetDir: String? = nil, buildDir: String? = nil) {
        self.targetDir = targetDir
        self.buildDir = buildDir
    }
}

/// A line-based reader for just those two keys. It is not a TOML parser: anything it does not
/// understand gives no key, and it never throws.
public enum CargoConfigParser {
    private enum Table { case none, build, other }

    public static func parse(_ text: String) -> CargoBuildKeys {
        var keys = CargoBuildKeys()
        var table = Table.none
        for raw in text.split(whereSeparator: \.isNewline) {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.isEmpty || line.hasPrefix("#") { continue }
            if line.hasPrefix("[") {
                table = header(line) == "build" ? .build : .other
                continue
            }
            guard let eq = line.firstIndex(of: "=") else { continue }
            let key = line[..<eq].filter { !$0.isWhitespace }
            let value = line[line.index(after: eq)...].trimmingCharacters(in: .whitespaces)
            switch (table, key) {
            case (.build, "target-dir"), (.none, "build.target-dir"):
                if let s = string(value) { keys.targetDir = s }
            case (.build, "build-dir"), (.none, "build.build-dir"):
                if let s = string(value) { keys.buildDir = s }
            default:
                break
            }
        }
        return keys
    }

    /// The table name of `[name]`, with spaces removed; "[[name]]" is never "build".
    private static func header(_ line: String) -> String? {
        guard !line.hasPrefix("[["), let end = line.firstIndex(of: "]") else { return nil }
        return line[line.index(after: line.startIndex)..<end].filter { !$0.isWhitespace }
    }

    /// One single-line string, basic or literal, optionally followed by a comment.
    private static func string(_ value: String) -> String? {
        guard let quote = value.first, quote == "\"" || quote == "'" else { return nil }
        if value.hasPrefix(String(repeating: quote, count: 3)) { return nil }
        var out = ""
        var i = value.index(after: value.startIndex)
        while i < value.endIndex {
            let c = value[i]
            if c == quote {
                let rest = value[value.index(after: i)...].trimmingCharacters(in: .whitespaces)
                guard rest.isEmpty || rest.hasPrefix("#"), !out.isEmpty else { return nil }
                return out
            }
            if c == "\\" && quote == "\"" {
                i = value.index(after: i)
                guard i < value.endIndex, value[i] == "\\" || value[i] == "\"" else { return nil }
                out.append(value[i])
            } else {
                out.append(c)
            }
            i = value.index(after: i)
        }
        return nil
    }
}

// MARK: - Is the directory shared?

/// One Cargo config file with the base folder its relative paths are measured from (the folder
/// that holds `.cargo`, as Cargo does).
public struct CargoConfigFile: Equatable, Sendable {
    public let baseDir: String
    public let keys: CargoBuildKeys
    public init(baseDir: String, keys: CargoBuildKeys) {
        self.baseDir = baseDir
        self.keys = keys
    }
}

public enum CargoTargetSharing {
    /// True when the effective `target-dir` or `build-dir` resolves outside this worktree, so
    /// every worktree that sees the same config shares one folder. `configs` run nearest first;
    /// the nearest file that sets a key decides it. Only a plain path gives a verdict: a `~`
    /// path or a `{template}` is no verdict (never a warning). The environment is not read.
    public static func isShared(worktreePath: String, configs: [CargoConfigFile], isCancelled: () -> Bool = { false }) -> Bool {
        let root = resolved(worktreePath, isCancelled: isCancelled)
        func outside(_ pick: (CargoBuildKeys) -> String?) -> Bool {
            guard let file = configs.first(where: { pick($0.keys) != nil }), let value = pick(file.keys) else { return false }
            if value.hasPrefix("~") || value.contains("{") { return false }
            let target = resolved(value.hasPrefix("/") ? value : file.baseDir + "/" + value, isCancelled: isCancelled)
            return !(target == root || target.hasPrefix(root + "/"))
        }
        return outside(\.targetDir) || outside(\.buildDir)
    }

    static func standardize(_ path: String) -> String {
        URL(fileURLWithPath: path).standardized.path
    }

    /// Cargo may not have created the output yet. Resolve the deepest existing ancestor
    /// so a missing suffix doesn't hide a link in the worktree or the output path.
    private static func resolved(_ path: String, isCancelled: () -> Bool) -> String {
        var ancestor = path as NSString
        var suffix: [String] = []
        while true {
            guard !isCancelled() else { return path }
            if let real = realpath(ancestor as String, nil) {
                defer { free(real) }
                let base = String(cString: real)
                return suffix.isEmpty ? base : standardize(base + "/" + suffix.reversed().joined(separator: "/"))
            }
            guard errno == ENOENT, ancestor.length > 1 else { return standardize(path) }
            suffix.append(ancestor.lastPathComponent)
            ancestor = ancestor.deletingLastPathComponent as NSString
        }
    }
}

/// Reads `.cargo/config` (falling back to `.cargo/config.toml`) in the worktree, each parent
/// folder and the home folder, as Cargo looks for them. Read only; a missing, unreadable or
/// invalid file is skipped.
public enum CargoConfigLoader {
    static let maxBytes = 64 * 1024
    static let maxAncestors = 64

    public static func load(
        worktreePath: String, homePath: String, read: (String) -> String? = readFile
    ) -> [CargoConfigFile] {
        var dirs: [String] = []
        var dir = CargoTargetSharing.standardize(worktreePath)
        for _ in 0..<maxAncestors {
            dirs.append(dir)
            if dir == "/" { break }
            dir = (dir as NSString).deletingLastPathComponent
            if dir.isEmpty { break }
        }
        let home = CargoTargetSharing.standardize(homePath)
        if !dirs.contains(home) { dirs.append(home) }
        var out: [CargoConfigFile] = []
        for d in dirs {
            let prefix = (d == "/" ? "" : d) + "/.cargo/"
            // Cargo reads the older extensionless file when both are there (and warns about it).
            for name in ["config", "config.toml"] {
                guard let text = read(prefix + name) else { continue }
                let keys = CargoConfigParser.parse(text)
                if keys != CargoBuildKeys() { out.append(CargoConfigFile(baseDir: d, keys: keys)) }
                break
            }
        }
        return out
    }

    /// The first 64 KiB of a regular file, or nil. A pipe or device is never opened.
    public static func readFile(_ path: String) -> String? {
        readFile(path, isCancelled: { false })
    }

    static func readFile(_ path: String, isCancelled: () -> Bool) -> String? {
        var s = stat()
        guard !isCancelled(), stat(path, &s) == 0, (s.st_mode & S_IFMT) == S_IFREG, !isCancelled(),
              let h = FileHandle(forReadingAtPath: path) else { return nil }
        defer { try? h.close() }
        guard !isCancelled(), let data = try? h.read(upToCount: maxBytes) else { return nil }
        return String(decoding: data, as: UTF8.self)
    }
}

// MARK: - Evidence from one scan

/// What one scan saw that the advice depends on. Plain facts.
public struct BuildEvidence: Equatable, Sendable {
    /// `Cargo.toml` at the worktree root.
    public var hasCargoManifest: Bool
    /// The effective Cargo target or build directory is outside this worktree.
    public var cargoTargetShared: Bool
    /// An ignored folder with a `pyvenv.cfg`.
    public var pythonVenv: Bool
    /// `go.mod` or `go.work` at the root. A Go build leaves no output in the worktree
    /// (Gate 1d, R3), so the module file is the only sign.
    public var goModule: Bool
    /// An ignored folder holding `CMakeCache.txt`.
    public var cmakeBuildDir: Bool
    /// An ignored `.gradle` folder.
    public var gradleDir: Bool

    public init(
        hasCargoManifest: Bool = false, cargoTargetShared: Bool = false, pythonVenv: Bool = false,
        goModule: Bool = false, cmakeBuildDir: Bool = false, gradleDir: Bool = false
    ) {
        self.hasCargoManifest = hasCargoManifest
        self.cargoTargetShared = cargoTargetShared
        self.pythonVenv = pythonVenv
        self.goModule = goModule
        self.cmakeBuildDir = cmakeBuildDir
        self.gradleDir = gradleDir
    }

    /// Reads only: directory listings already made by the scan, a few `stat` calls and the Cargo
    /// config files. `directories` are the ignored folders relative to the worktree.
    static func gather(
        worktreePath: String, rootNames: Set<String>, directories: [String], homePath: String,
        isCancelled: () -> Bool = { false }, read: ((String) -> String?)? = nil
    ) -> BuildEvidence {
        let fm = FileManager.default
        var e = BuildEvidence()
        e.goModule = rootNames.contains("go.mod") || rootNames.contains("go.work")
        e.hasCargoManifest = rootNames.contains("Cargo.toml")
        if e.hasCargoManifest {
            let configs = CargoConfigLoader.load(worktreePath: worktreePath, homePath: homePath) { path in
                guard !isCancelled() else { return nil }
                if let read { return read(path) }
                return CargoConfigLoader.readFile(path, isCancelled: isCancelled)
            }
            guard !isCancelled() else { return e }
            e.cargoTargetShared = CargoTargetSharing.isShared(worktreePath: worktreePath, configs: configs, isCancelled: isCancelled)
        }
        for d in directories.prefix(200) {
            guard !isCancelled() else { return e }
            let last = (d as NSString).lastPathComponent
            let full = (worktreePath as NSString).appendingPathComponent(d)
            if last == ".gradle" { e.gradleDir = true }
            if !e.pythonVenv, last == ".venv" || last == "venv",
               fm.fileExists(atPath: full + "/pyvenv.cfg") { e.pythonVenv = true }
            guard !isCancelled() else { return e }
            if !e.cmakeBuildDir, fm.fileExists(atPath: full + "/CMakeCache.txt") { e.cmakeBuildDir = true }
        }
        return e
    }
}

// MARK: - The switches

public enum BuildEcosystem: Sendable, Hashable, CaseIterable {
    case python, go, cpp, gradle
}

/// One constant per ecosystem. Each stays `false` until its BO-7 measurement (P-1, G-1, C-1,
/// J-1) passes; a later small PR flips one. The Cargo warning is on: it rests on SPIKE-RUST's
/// measured result (M2, M3). Python is on: P-1 passed (Gate 1e, 2.03 MiB against a 17.22 MiB
/// line). Go stays off (G-1 failed its line), C++ stays off (C-1 skipped, no tool) and Gradle
/// stays off (J-1 pending).
public enum BuildAdviceGate {
    public static let cargoSharedTargetWarning = true
    public static let python = true
    public static let go = false
    public static let cpp = false
    public static let gradle = false

    public static func enabled(_ e: BuildEcosystem) -> Bool {
        switch e {
        case .python: return python
        case .go: return go
        case .cpp: return cpp
        case .gradle: return gradle
        }
    }
}

/// Which advice is on. `shipped` follows `BuildAdviceGate`; tests build their own.
public struct BuildAdviceSettings: Equatable, Sendable {
    public var cargoWarning: Bool
    public var enabled: Set<BuildEcosystem>

    public init(cargoWarning: Bool, enabled: Set<BuildEcosystem>) {
        self.cargoWarning = cargoWarning
        self.enabled = enabled
    }

    public static let shipped = BuildAdviceSettings(
        cargoWarning: BuildAdviceGate.cargoSharedTargetWarning,
        enabled: Set(BuildEcosystem.allCases.filter(BuildAdviceGate.enabled)))
    public static let all = BuildAdviceSettings(cargoWarning: true, enabled: Set(BuildEcosystem.allCases))
}

// MARK: - The advice

/// One sentence (or short paragraph) and a docs link. Never a button; nothing here changes anything.
public struct BuildAdviceItem: Equatable, Sendable, Identifiable {
    public enum Kind: Sendable, Equatable { case warning, advice }

    public let kind: Kind
    public let text: String
    /// Repository-relative path, with an optional `#anchor`.
    public let docPath: String
    public var id: String { docPath }

    public var docURL: URL {
        URL(string: BuildAdvice.docsBase + docPath) ?? URL(string: BuildAdvice.docsBase)!
    }
}

public enum BuildAdvice {
    public static let docsBase = "https://github.com/dills122/tadpole/blob/main/"
    private static let design = "docs/design/build-output-adapters.md"
    /// Python advice rests on the P-1 measurement (Gate 1e, section 2): passed 2026-12-08.
    static let pythonText = "This Python environment is a full copy in each worktree. Using uv with its cache on the same volume measured about 2 MiB per extra worktree instead of about 115 MiB (measured, Gate 1e)."
    static let pythonDoc = "docs/gates/gate-1e.md#2-p-1-r14-uv-sync-clone-link-mode-cache-on-the-images-volume"

    public static func items(evidence e: BuildEvidence, worktreeCount: Int, settings: BuildAdviceSettings) -> [BuildAdviceItem] {
        var out: [BuildAdviceItem] = []
        // "Several worktrees" is only true with at least two.
        if settings.cargoWarning, e.hasCargoManifest, e.cargoTargetShared, worktreeCount >= 2 {
            out.append(BuildAdviceItem(
                kind: .warning,
                text: "Several worktrees share one Cargo target directory. A build in one can run another's code (measured, SPIKE-RUST). Use a target directory per worktree.",
                docPath: "docs/gates/evidence/rust-target.md"))
        }
        if settings.enabled.contains(.python), e.pythonVenv {
            out.append(BuildAdviceItem(
                kind: .advice,
                text: BuildAdvice.pythonText,
                docPath: BuildAdvice.pythonDoc))
        }
        if settings.enabled.contains(.go), e.goModule {
            out.append(BuildAdviceItem(
                kind: .advice,
                text: "This is a Go module. Go keeps one build cache for all worktrees, but without -trimpath its entries depend on each worktree's folder. Build with -trimpath (for example GOFLAGS=-trimpath) so worktrees can reuse each other's compiled packages.",
                docPath: design + "#44-go"))
        }
        if settings.enabled.contains(.cpp), e.cmakeBuildDir {
            out.append(BuildAdviceItem(
                kind: .advice,
                text: "This worktree has a CMake build folder. A build folder records the folder it was configured in, so it cannot be copied to another worktree. Use a compiler cache such as ccache, with its file-clone option, on the same volume as your worktrees.",
                docPath: design + "#43-c-and-c-cmake-and-ninja"))
        }
        if settings.enabled.contains(.gradle), e.gradleDir {
            out.append(BuildAdviceItem(
                kind: .advice,
                text: "This worktree has a Gradle project folder (.gradle). Turn on the Gradle build cache (org.gradle.caching=true) so worktrees can reuse each other's task outputs. This mainly saves time: each worktree's build folder still holds its own unpacked outputs, so disk may not fall.",
                docPath: design + "#46-jvm-gradle-and-maven"))
        }
        return out
    }
}

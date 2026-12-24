import Foundation
import TadpoleClient
import TadpoleCore

/// Where one worktree's ignored-folder scan stands.
public enum ScanState: Equatable, Sendable {
    case notScanned
    case scanning
    case done(IgnoredScan)
    case failed(String)
}

/// The space screen's words. Display only: the daemon owns the physical numbers, the
/// scanner owns the logical ones, and this type labels each for what it is.
///
/// Two kinds of number are never mixed:
/// - **logical** (sum of file sizes) and **allocated** (blocks reserved) come from the app's
///   own bounded walk of the ignored folders; both count blocks shared with other
///   worktrees in full;
/// - **incremental physical** (private and shared bytes) comes from the service, per
///   whole worktree. It is not available per folder, and no per-folder physical number
///   is invented here.
public struct SpacePresentation: Equatable, Sendable {
    public struct DirectoryRow: Equatable, Sendable, Identifiable {
        public let name: String
        public let logicalText: String
        /// Empty when the folder was not measured.
        public let allocatedText: String
        public let linksText: String
        public var id: String { name }
    }

    public struct Section: Equatable, Sendable, Identifiable {
        public let id: String
        public let title: String
        public let path: String
        /// The service's incremental physical estimate, or "not measured" in words.
        public let physicalText: String
        public let scanText: String
        /// The summed logical size of the ignored folders, nil until a scan produced numbers.
        public let logicalTotalText: String?
        public let directories: [DirectoryRow]
        public let looseFilesText: String?
        public let advice: [String]
        /// BO-6: the Cargo warning and the per-ecosystem advice, text and a docs link each.
        public let buildAdvice: [BuildAdviceItem]
        public let canScan: Bool
        /// A scan of this worktree is running, so Stop has something to end.
        public let isScanning: Bool
        /// The table's columns (docs/design/app-ui.md 4.6.4). Private bytes sort the table; an unmeasured
        /// row says so in words and has an empty bar.
        public let isMeasured: Bool
        public let privateBytes: Int
        public let privateText: String
        public let sharedText: String
        public let reclaimableText: String
        /// The ignored-folders column: not scanned, scanning, or the largest folder named.
        public var privateLabel: String { "\(title), Private: \(privateText)" }
        public var sharedLabel: String { "\(title), Shared: \(sharedText)" }
        public var reclaimableLabel: String { "\(title), Reclaimable: \(reclaimableText)" }
        public let foldersText: String
        /// 0 to 1, scaled to the largest row (`barFraction(bytes:largest:)`). A picture only.
        public internal(set) var barFraction: Double
    }

    public let notice: [String]
    public let sections: [Section]
    /// Whether "Scan all" has anything to scan and no scan is running.
    public var canScanAll: Bool { !canStop && sections.contains(where: \.canScan) }
    /// Whether a scan is running, so "Stop" is on.
    public var canStop: Bool { sections.contains(where: \.isScanning) }

    /// Shown under the table and in the (i) popover, not part of `noticeLines`. The owner's decision of
    /// 2026-12-08 on issue #210: the real-snapshot check has not run, so "freed" is not promised.
    public static let snapshotCaveat =
        "On a Mac with Time Machine local snapshots, the space actually freed by a removal can be lower than these numbers."

    /// How long a bar is, 0 to 1, against the largest row. Zero, negative and "no largest" are empty;
    /// a number is never above full.
    public static func barFraction(bytes: Int, largest: Int) -> Double {
        guard bytes > 0, largest > 0 else { return 0 }
        return min(1, Double(bytes) / Double(largest))
    }

    public static let noticeLines = [
        "Logical size is the sum of file sizes. It counts bytes shared with other worktrees in full.",
        "Allocated size is what the disk reserves for the files, shared blocks included in full. Neither number is what removing a folder would free.",
        "Incremental physical bytes are the service's estimate for one whole worktree: bytes only this worktree holds (private) and bytes it shares. They are not available per folder.",
        "Folder sizes come from a bounded scan run on request in this app. If it hits its limit, the numbers say \"at least\" or \"not measured\".",
    ]

    /// `measuring` is true while the app is still asking the service for sizes it has not measured yet
    /// (issue #260): a worktree with no numbers and no unmeasurable files then says "Measuring…".
    public static func make(
        worktrees: [Worktree], scans: [String: ScanState], advice settings: BuildAdviceSettings = .shipped,
        measuring: Bool = false
    ) -> SpacePresentation {
        // Largest private bytes first, unmeasured last; the stable sort keeps the service's order on ties.
        let detached = detachedTitles(worktrees)
        let sorted = worktrees.map {
            section($0, title: $0.branch ?? detached[$0.id] ?? "", scans[$0.id] ?? .notScanned, count: worktrees.count, settings, measuring)
        }
            .enumerated().sorted { a, b in
                a.element.privateBytes != b.element.privateBytes
                    ? a.element.privateBytes > b.element.privateBytes : a.offset < b.offset
            }.map(\.element)
        let largest = sorted.map(\.privateBytes).max() ?? 0
        return SpacePresentation(
            notice: noticeLines,
            sections: sorted.map { var r = $0; r.barFraction = barFraction(bytes: r.privateBytes, largest: largest); return r })
    }

    // MARK: Section

    /// The titles of the worktrees with no branch, by id. The commit alone cannot tell two of them apart (issue #973),
    /// so each also says its folder, with as many parents as it takes to be unlike every other one at the same commit.
    private static func detachedTitles(_ worktrees: [Worktree]) -> [String: String] {
        let detached = worktrees.filter { $0.branch == nil }.map {
            (id: $0.id, commit: String($0.head.prefix(7)), parts: $0.path.split(separator: "/"))
        }
        func ending(_ commit: String, _ parts: [Substring], _ count: Int) -> String {
            "\(commit)/\(parts.suffix(count).joined(separator: "/"))"
        }
        // How many at each commit end in the same folders. One pass: the list is worded again at every scan step.
        var endings: [String: Int] = [:]
        for d in detached {
            for count in stride(from: 1, through: d.parts.count, by: 1) {
                endings[ending(d.commit, d.parts, count), default: 0] += 1
            }
        }
        var titles: [String: String] = [:]
        for d in detached {
            func shared(_ count: Int) -> Bool { endings[ending(d.commit, d.parts, count), default: 0] > 1 }
            var count = 1
            while count < d.parts.count, shared(count) { count += 1 }
            // Still shared means this whole path ends another one: it is shown from the root.
            let folder = (shared(count) ? "/" : "") + d.parts.suffix(count).joined(separator: "/")
            titles[d.id] = "detached at \(d.commit) · \(folder)"
        }
        return titles
    }

    private static func section(
        _ w: Worktree, title: String, _ state: ScanState, count: Int, _ settings: BuildAdviceSettings, _ measuringNow: Bool
    ) -> Section {
        let scan: IgnoredScan? = { if case .done(let s) = state { return s } else { return nil } }()
        let usable = scan?.unavailableReason == nil ? scan : nil
        let (blocked, canScanState) = scanability(w.presence, state)
        let sp = w.space
        let measured = !PlainWords.isUnmeasured(sp)
        let measuring = !measured && measuringNow && sp.unmeasurable.files == 0
        return Section(
            id: w.id,
            title: title,
            path: w.path,
            physicalText: measuring ? "Incremental physical: \(PlainWords.measuringWords.lowercased())" : physical(w.space),
            scanText: blocked ?? scanText(state),
            logicalTotalText: usable.flatMap(logicalTotal),
            directories: usable?.directories.map(row) ?? [],
            looseFilesText: usable?.looseFiles.map(loose),
            advice: usable.map(advice) ?? [],
            buildAdvice: usable.map { BuildAdvice.items(evidence: $0.build, worktreeCount: count, settings: settings) } ?? [],
            canScan: canScanState,
            isScanning: state == .scanning,
            isMeasured: measured, privateBytes: measured ? w.space.privateBytes : 0,
            privateText: measured ? ByteFormat.string(w.space.privateBytes) : (measuring ? PlainWords.measuringWords : "Space not measured"),
            sharedText: measured ? ByteFormat.string(w.space.sharedBytes) : "",
            reclaimableText: reclaimable(w, measured: measured),
            foldersText: blocked ?? foldersText(state),
            barFraction: 0)
    }

    /// What the Reclaimable column says. The main checkout is never removed by Tadpole, so a figure there, even
    /// "about 0 B", would read as a measured estimate of something that can be freed (issue #604).
    public static let notRemovableWords = "Not removable"

    private static func reclaimable(_ w: Worktree, measured: Bool) -> String {
        guard measured else { return "" }
        if w.kind == .main { return notRemovableWords }
        return "about \(ByteFormat.string(w.space.estimatedReclaimableBytes))"
    }

    private static func foldersText(_ s: ScanState) -> String {
        switch s {
        case .notScanned: return "Ignored folders not scanned"
        case .scanning: return "Scanning ignored folders…"
        case .failed: return "Could not scan ignored folders"
        case .done(let scan):
            if scan.unavailableReason != nil { return "Git could not list ignored folders" }
            let sized = scan.directories.compactMap { d in d.stats.map { (d.name, $0) } }
                .sorted { $0.1.logicalBytes > $1.1.logicalBytes }
            guard let (name, stats) = sized.first else {
                if scan.directories.isEmpty, let loose = scan.looseFiles { return Self.loose(loose) }
                return scan.directories.isEmpty ? "Nothing ignored by Git" : "Ignored folders not measured (scan limit reached)"
            }
            let more = scan.directories.count - 1
            return "\(name) \(ByteFormat.string(stats.logicalBytes))" + (stats.truncated ? " (at least)" : "")
                + (more > 0 ? ", \(more) more" : "")
        }
    }

    private static func scanability(_ p: Presence, _ state: ScanState) -> (blocked: String?, can: Bool) {
        switch p {
        case .present: return (nil, state != .scanning)
        case .missing: return ("Not scanned: the folder is missing", false)
        case .volumeOffline: return ("Not scanned: the volume is offline", false)
        case .unknown: return ("Not scanned: presence unknown", false)
        }
    }

    private static func scanText(_ s: ScanState) -> String {
        switch s {
        case .notScanned: return "Ignored folders not scanned yet"
        case .scanning: return "Scanning ignored folders"
        case .failed(let why): return "Ignored folders could not be scanned: \(why)"
        case .done(let scan):
            if let why = scan.unavailableReason { return "Ignored folders could not be listed by Git: \(why)" }
            if !scan.isComplete {
                if scan.looseFiles?.hadReadFailure == true || scan.directories.contains(where: { $0.stats?.hadReadFailure == true }) {
                    return "Partial scan. Some files or folders could not be read. The totals may be higher."
                }
                return "Partial scan: the limit was reached, so sizes marked \"at least\" or \"not measured\" are lower bounds or missing"
            }
            if scan.directories.isEmpty && scan.looseFiles == nil { return "Nothing ignored by Git in this worktree" }
            return "Scanned ignored folders"
        }
    }

    // MARK: The service's numbers

    private static func files(_ n: Int) -> String { "\(n) file\(n == 1 ? "" : "s")" }

    /// Same rule as the worktree list (WorktreesPresentation.isUnmeasured): all three byte
    /// fields zero means the service has not measured it, which is not "0 B".
    static func physical(_ s: WorktreeSpace) -> String {
        let n = s.unmeasurable.files
        let unmeasured = s.sharedBytes == 0 && s.privateBytes == 0 && s.estimatedReclaimableBytes == 0
        if unmeasured {
            return n > 0
                ? "Incremental physical: not measured (\(files(n)) could not be measured)"
                : "Incremental physical: not measured"
        }
        let base = "Incremental physical (service estimate): \(ByteFormat.string(s.privateBytes)) private to this worktree, "
            + "\(ByteFormat.string(s.sharedBytes)) shared with others"
        guard n > 0 else { return base }
        // A bound of 0 beside files that could not be measured is no figure: leave it out.
        let bound = s.unmeasurable.allocatedUpperBoundBytes > 0
            ? " (at most \(ByteFormat.string(s.unmeasurable.allocatedUpperBoundBytes)) allocated, not counted)"
            : ""
        return base + "; \(files(n)) could not be measured" + bound
    }

    // MARK: The app's scan

    private static func logicalTotal(_ scan: IgnoredScan) -> String? {
        var total = 0
        var lowerBound = false
        for d in scan.directories {
            guard let s = d.stats else { lowerBound = true; continue }
            total += s.logicalBytes
            if s.truncated { lowerBound = true }
        }
        if let l = scan.looseFiles {
            total += l.logicalBytes
            if l.truncated { lowerBound = true }
        }
        return "Logical size of ignored folders: " + (lowerBound ? "at least " : "") + ByteFormat.string(total)
    }

    private static func row(_ d: IgnoredDirectory) -> DirectoryRow {
        guard let s = d.stats else {
            return DirectoryRow(name: d.name, logicalText: "not measured (scan limit reached)", allocatedText: "", linksText: "")
        }
        let bound = s.truncated ? "at least " : ""
        return DirectoryRow(
            name: d.name,
            logicalText: "\(bound)\(ByteFormat.string(s.logicalBytes)) logical (\(bound)\(files(s.files)))",
            allocatedText: "\(bound)\(ByteFormat.string(s.allocatedBytes)) allocated on disk, shared blocks counted in full",
            linksText: links(s))
    }

    private static func links(_ s: DirectoryStats) -> String {
        if s.truncated && s.files == 0 { return "" }
        switch s.linkEvidence {
        case .noFiles: return "no files"
        case .hardLinks: return "\(s.hardLinkedFiles) of \(s.files) files are hard-linked (shared with other paths)"
        case .someHardLinks: return "\(s.hardLinkedFiles) of \(s.files) files are hard-linked"
        case .noHardLinks: return "no hard links found (a copy-on-write clone cannot be told from a copy this way)"
        }
    }

    private static func loose(_ s: DirectoryStats) -> String {
        let bound = s.truncated ? "at least " : ""
        let count = files(s.files).replacingOccurrences(of: "file", with: "ignored file")
        return "\(bound)\(count) outside those folders: \(bound)\(ByteFormat.string(s.logicalBytes)) logical"
    }

    // MARK: Advice

    /// Package-manager facts from docs/gates/evidence/node-deps-spike.md: one Mac, installs
    /// with lifecycle scripts off, a handful of repositories. Worded as that, never as a
    /// promise. Only the managers the spike measured get advice.
    static func advice(_ scan: IgnoredScan) -> [String] {
        let pms = scan.packageManagers
        guard !pms.isEmpty else { return [] }
        var out: [String] = []
        if pms.count > 1 {
            out.append("More than one lockfile was found (\(pms.map(\.displayName).joined(separator: ", "))), so the tree may come from either.")
        }
        let modules = scan.directories.first { $0.name == "node_modules" || $0.name.hasSuffix("/node_modules") }?.stats
        for pm in pms {
            switch pm {
            case .npm, .yarnClassic:
                out.append("\(pm.displayName): every worktree gets its own full copy of node_modules. "
                    + "In the spike, an added worktree cost 611.9 MiB (npm) and 1262.1 MiB (yarn classic) of new disk, "
                    + "measured in a spike on one Mac with install scripts off. Tadpole does not share these files today.")
            case .pnpm:
                out.append(pnpmAdvice(modules))
            case .bun:
                out.append("bun: on a Mac volume that supports it, bun clones files instead of copying them. "
                    + "In the spike an added worktree cost under the 64 MiB measurement floor, measured on one small repository.")
            case .yarnOther:
                out.append("\(pm.displayName): not measured, so there is no advice.")
            }
        }
        return out
    }

    private static func pnpmAdvice(_ modules: DirectoryStats?) -> String {
        guard let m = modules, m.files > 0 else {
            return "pnpm: no node_modules files were counted, so nothing can be said about sharing."
        }
        switch m.linkEvidence {
        case .hardLinks, .someHardLinks:
            return "pnpm: \(m.hardLinkedFiles) of \(m.files) files are hard-linked from a store, which costs little per extra worktree "
                + "while the store is on the same volume as the worktrees (spike: 0.5 MiB per added worktree, measured on one repository)."
        case .noHardLinks, .noFiles:
            return "pnpm: no hard links were found in node_modules. pnpm falls back to copying when its store is on a different volume "
                + "(spike: 309.9 MiB against 0.5 MiB, one run). Whether that is the cause here is not confirmed; "
                + "a copy-on-write clone also shows no hard links."
        }
    }
}

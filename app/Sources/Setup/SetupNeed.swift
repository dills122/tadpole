import Foundation
import TadpoleCore

/// Whether the app should offer the setup screen when it opens (docs/design/install-and-setup.md 5.4: when the
/// record is missing, or the app is newer than the record).
public enum SetupNeed: Equatable, Sendable {
    case notNeeded
    case firstTime
    case finishUpdating

    public static func decide(record: InstallRecord, bundleVersion: String?, hasBundledProgram: Bool) -> SetupNeed {
        // An app with no `tadpole` inside it (a build run from the command line) has nothing to run: stay quiet.
        guard hasBundledProgram else { return .notNeeded }
        switch record {
        case .missing, .unreadable:
            return .firstTime
        case .version(let installed):
            guard let bundleVersion else { return .notNeeded }
            return SemanticVersion.isOlder(installed, than: bundleVersion) ? .finishUpdating : .notNeeded
        }
    }
}

/// Version order as semver.org words it: the numbers first, then a version with a pre-release part (`0.1.0-alpha.2`)
/// sorts before the same numbers without one (`0.1.0`). A plain numeric string compare gets that backwards.
enum SemanticVersion {
    static func isOlder(_ a: String, than b: String) -> Bool { compare(a, b) == .orderedAscending }

    static func compare(_ a: String, _ b: String) -> ComparisonResult {
        let x = split(a), y = split(b)
        let core = x.core.compare(y.core, options: .numeric)
        if core != .orderedSame { return core }
        let pre: ComparisonResult
        switch (x.pre, y.pre) {
        case (nil, nil): pre = .orderedSame
        case (nil, _): pre = .orderedDescending
        case (_, nil): pre = .orderedAscending
        case (let p?, let q?): pre = comparePreRelease(p, q)
        }
        if pre != .orderedSame { return pre }
        // A rehearsal (`-rc<N>`, docs/release.md) sorts before the same version without it; rc numbers are numeric.
        switch (x.rc, y.rc) {
        case (let m?, let n?): return m == n ? .orderedSame : (m < n ? .orderedAscending : .orderedDescending)
        case (_?, nil): return .orderedAscending
        case (nil, _?): return .orderedDescending
        case (nil, nil): return .orderedSame
        }
    }

    private static func split(_ version: String) -> (core: String, pre: [Substring]?, rc: Int?) {
        let noBuild = version.split(separator: "+", maxSplits: 1, omittingEmptySubsequences: false)[0]
        // Strip a trailing `-rc<digits>` (as scripts/appcast-ci.sh's rehearsal rule does) before the SemVer split.
        var text = noBuild
        var rc: Int?
        if let dash = text.lastIndex(of: "-"), dash > text.startIndex {
            let tail = text[text.index(after: dash)...]
            let digits = tail.dropFirst(2)
            if tail.hasPrefix("rc"), !digits.isEmpty, digits.allSatisfy({ $0.isASCII && $0.isNumber }),
               let number = Int(digits) {
                text = text[..<dash]
                rc = number
            }
        }
        let parts = text.split(separator: "-", maxSplits: 1, omittingEmptySubsequences: false)
        let pre = parts.count > 1 ? parts[1].split(separator: ".", omittingEmptySubsequences: false) : nil
        return (String(parts[0]), pre, rc)
    }

    private static func comparePreRelease(_ a: [Substring], _ b: [Substring]) -> ComparisonResult {
        for (x, y) in zip(a, b) {
            switch (Int(x), Int(y)) {
            case (let m?, let n?): if m != n { return m < n ? .orderedAscending : .orderedDescending }
            case (_?, nil): return .orderedAscending
            case (nil, _?): return .orderedDescending
            case (nil, nil): if x != y { return x < y ? .orderedAscending : .orderedDescending }
            }
        }
        if a.count == b.count { return .orderedSame }
        return a.count < b.count ? .orderedAscending : .orderedDescending
    }
}

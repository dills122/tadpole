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
        let (coreA, preA) = split(a), (coreB, preB) = split(b)
        let core = coreA.compare(coreB, options: .numeric)
        if core != .orderedSame { return core }
        switch (preA, preB) {
        case (nil, nil): return .orderedSame
        case (nil, _): return .orderedDescending
        case (_, nil): return .orderedAscending
        case (let x?, let y?): return comparePreRelease(x, y)
        }
    }

    private static func split(_ version: String) -> (core: String, pre: [Substring]?) {
        let noBuild = version.split(separator: "+", maxSplits: 1, omittingEmptySubsequences: false)[0]
        let parts = noBuild.split(separator: "-", maxSplits: 1, omittingEmptySubsequences: false)
        let pre = parts.count > 1 ? parts[1].split(separator: ".", omittingEmptySubsequences: false) : nil
        return (String(parts[0]), pre)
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

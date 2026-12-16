import Foundation
import TadpoleClient

/// What the dialogs say about launcher coverage. A pure function of `diagnostics.status`
/// (and, for one repository, its `Repo.counts`). It decides nothing: the daemon reports
/// which launchers it has seen and which worktrees it manages, the app only words it.
///
/// The wording rule: coverage is a claim about what Tadpole has *observed*. Only
/// `managed` is ever worded as covered. `missed`, `unknown`, `unmanaged` and `pending`
/// are all worded as "not covered (yet)", and nothing here says "protected" or "all covered".
public struct CoverageExplanation: Equatable, Sendable {
    public struct LauncherLine: Equatable, Sendable, Identifiable {
        public var id: String { launcher }
        /// The service's id ("claude_cli"): the identity of the row.
        public let launcher: String
        /// What the screen says: the name the Set up rows use ("Claude Code (terminal)"), or the id for a program this
        /// app has no name for (`LauncherNames`).
        public var name: String { LauncherNames.name(for: launcher) }
        public let state: CoverageState
        /// One short label: "Seen using Tadpole", "Not seen in 7 days", ...
        public let label: String
        public let detail: String
        public var isCovered: Bool { state == .managed }
    }

    public struct DelegationLine: Equatable, Sendable, Identifiable {
        public var id: String { reason.rawValue }
        public let reason: DelegateReason
        public let count: Int
        public let text: String
    }

    /// First sentence of the section (the repository dialogs).
    public let headline: String
    /// The Launchers screen (docs/design/app-ui.md 4.6.8): what the page is for, then "your worktrees" as
    /// plain sentences, then the requests handed to plain Git joined to their reasons.
    public let purpose: String
    public let worktreeLines: [String]
    public let delegationSummary: String?
    /// Always shown: what the word "covered" means here.
    public let footnote: String
    public let launchers: [LauncherLine]
    /// Requests Tadpole handed to plain Git, summed per reason (across repositories unless
    /// the explanation is for one repository).
    public let delegations: [DelegationLine]
    /// Explains Missed worktrees. Nil when none are reported missed.
    public let missed: MissedExplanation?
    /// The repository's own counts as sentences, nil for the global (before enrolling) view.
    public let repoLines: [String]

    public struct MissedExplanation: Equatable, Sendable {
        public let count: Int
        /// "Missed because re-share is off".
        public let title: String
        public let text: String
    }

    public static let screenTitle = "Launchers"
    public static let screenQuestion = "Which programs make your worktrees, and does Tadpole see them?"
    static let purposeText =
        "Tadpole saves disk space only for worktrees made through its Git shim. This page shows what it has actually seen."

    public static let footnoteText =
        "Covered means Tadpole has seen the worktree created through its Git shim. "
        + "It is not a promise about worktrees made some other way."

    /// `repo` nil: the global picture (before a repository is chosen).
    public static func make(status: StatusResult, repo: Repo? = nil) -> CoverageExplanation {
        let c = repo.map { ($0.counts.worktrees, $0.counts.managed, $0.counts.missed) }
            ?? (status.counts.worktrees, status.counts.managed, status.counts.missed)
        let (total, managed, missed) = c

        let headline: String
        if total == 0 {
            headline = "No worktrees to report on yet."
        } else if managed == total {
            headline = total == 1
                ? "The 1 worktree here was created through Tadpole."
                : "All \(total) worktrees here were created through Tadpole."
        } else {
            headline = "\(managed) of \(total) worktrees were made through Tadpole. The rest were not, or Tadpole cannot tell."
        }

        // A reason this app has not heard of has no sentence yet (ADR-1.2), so it is left out of the lines.
        var perReason: [DelegateReason: Int] = [:]
        for d in status.delegations ?? [] where !d.reason.isUnrecognized && (repo == nil || d.repoId == repo?.id) {
            perReason[d.reason, default: 0] += d.count
        }
        let delegations = DelegateReason.allCases.compactMap { reason -> DelegationLine? in
            guard let n = perReason[reason], n > 0 else { return nil }
            return DelegationLine(reason: reason, count: n, text: delegationText(reason, count: n))
        }

        let counts = repo.map(\.counts).map { ($0.pending, $0.unknown) } ?? (status.counts.pending, status.counts.unknown)
        return CoverageExplanation(
            headline: headline,
            purpose: purposeText,
            worktreeLines: worktreeLines(total: total, managed: managed, unsure: counts.0 + counts.1),
            delegationSummary: delegationSummary(perReason),
            footnote: footnoteText,
            launchers: status.launchers.map(launcherLine),
            delegations: delegations,
            missed: missed > 0 ? missedExplanation(count: missed) : nil,
            repoLines: repo.map { repoLines($0.counts) } ?? [])
    }

    // MARK: The Launchers page's summary (owner decision 2026-12-15)

    /// The one line shown: the first "your worktrees" sentence ("2 of 5 were made through Tadpole.").
    public var summaryLine: String { worktreeLines.first ?? "" }

    /// The sentences folded under the summary, word for word: the rest of "your worktrees", then what was handed to
    /// plain Git.
    public var summaryDetails: [String] { Array(worktreeLines.dropFirst()) + (delegationSummary.map { [$0] } ?? []) }

    /// The folded line's title: "Why not all?" when some worktrees were not made through Tadpole.
    public var summaryDisclosureTitle: String {
        worktreeLines.count > 1 ? Self.whyNotAllTitle : Self.handedToPlainGitTitle
    }

    public static let whyNotAllTitle = "Why not all?"
    public static let handedToPlainGitTitle = "Handed to plain Git"
    public static let notAnsweringText = "Coverage is not available while the Tadpole service is not answering."

    // MARK: Your worktrees (the Launchers screen)

    /// "7 of 14 were made through Tadpole." and what that means for the rest. Worktrees still being
    /// checked or not known are not called full copies: only a worktree made without Tadpole is.
    static func worktreeLines(total: Int, managed: Int, unsure: Int) -> [String] {
        if total == 0 { return ["No worktrees to report on yet."] }
        if managed == total { return [total == 1 ? "The 1 worktree here was made through Tadpole." : "All \(total) were made through Tadpole."] }
        let rest = total - managed
        let first = "\(managed) of \(total) were made through Tadpole."
        if unsure > 0 {
            return [first, "\(rest) were not, or Tadpole cannot tell yet. Those made without Tadpole work normally, but are full copies."]
        }
        return [first, rest == 1
            ? "1 was not. It works normally, but it is a full copy."
            : "\(rest) were not. They work normally, but each is a full copy."]
    }

    // MARK: Launchers

    static func launcherLine(_ l: LauncherCoverage) -> LauncherLine {
        let (label, detail): (String, String)
        switch l.coverage.state {
        case .managed:
            (label, detail) = ("Seen using Tadpole", "Worktrees it creates go through Tadpole.")
        case .missed:
            // Owner answer L5, 2026-12-09: say what was observed (nothing in 7 days), not "yet".
            (label, detail) = ("Not seen in 7 days",
                "Tadpole has not seen it create a worktree through the Git shim in the last 7 days. "
                + "Until it does, assume it bypasses Tadpole.")
        case .pending:
            (label, detail) = ("Being checked", pendingText(l.coverage.reason))
        case .unmanaged:
            (label, detail) = ("Bypasses Tadpole", "It creates worktrees without Tadpole. Those worktrees are not covered.")
        case .unknown, .unrecognized:
            // A state this app has not heard of is worded as "not known", never as covered (ADR-1.3).
            (label, detail) = ("Not known", "Tadpole could not tell. Treat it as not covered.")
        }
        return LauncherLine(launcher: l.launcher, state: l.coverage.state, label: label, detail: detail)
    }

    static func pendingText(_ reason: PendingReason?) -> String {
        switch reason {
        case .busyProcess?: return "A program is still using it, so Tadpole is waiting. Not covered yet."
        case .recentChange?: return "It changed a moment ago, so Tadpole is waiting. Not covered yet."
        case .awaitingSettle?: return "Tadpole is waiting for it to settle. Not covered yet."
        case .permissionUnknown?: return "Tadpole is not sure it may look at it. Not covered yet."
        case nil, .unrecognized?: return "Tadpole is still checking. Not covered yet."
        }
    }

    // MARK: Missed

    /// Wire coverage has no "why" for Missed. This sentence is the app's wording of the
    /// owner's decision (backlog v2, item 2.7r: adoption is unavailable while re-share is
    /// off), not something the daemon reported. When re-share is switched on, change it here.
    static func missedExplanation(count: Int) -> MissedExplanation {
        MissedExplanation(
            count: count,
            title: "Missed because re-share is off",
            text: (count == 1 ? "1 worktree was" : "\(count) worktrees were")
                + " not created through Tadpole. Tadpole cannot take over existing worktrees while re-share is off, "
                + "so they stay ordinary Git worktrees with their own copy of every file. "
                + "Nothing in them is changed or moved. Tadpole looks again after a restart.")
    }

    static func repoLines(_ n: RepoCounts) -> [String] {
        var out = ["\(n.worktrees) worktree\(n.worktrees == 1 ? "" : "s"), \(n.managed) made through Tadpole."]
        let rest: [(Int, String)] = [
            (n.pending, "being checked (not covered yet)"), (n.missed, "made without Tadpole (not covered)"),
            (n.unmanaged, "outside Tadpole (not covered)"), (n.unknown, "not known (treat as not covered)"),
        ]
        for (count, text) in rest where count > 0 { out.append("\(count) \(text).") }
        return out
    }

    // MARK: Delegations

    /// "12 requests ran plain Git instead, because ... (9) or because ... (3). Git made those worktrees
    /// correctly; they are not shared." Largest reason first; one reason has no count.
    static func delegationSummary(_ perReason: [DelegateReason: Int]) -> String? {
        let order = DelegateReason.allCases
        let reasons = perReason.filter { $0.value > 0 }
            .sorted { $0.value != $1.value ? $0.value > $1.value : order.firstIndex(of: $0.key)! < order.firstIndex(of: $1.key)! }
        guard !reasons.isEmpty else { return nil }
        let total = reasons.reduce(0) { $0 + $1.value }
        let parts = reasons.map { reasons.count == 1 ? delegateWhy($0.key) : "\(delegateWhy($0.key)) (\($0.value))" }
        let why = parts.count == 1
            ? parts[0] : parts.dropLast().joined(separator: ", ") + " or " + parts[parts.count - 1]
        let head = total == 1 ? "1 request ran" : "\(total) requests ran"
        let tail = total == 1
            ? "Git made that worktree correctly; it is not shared." : "Git made those worktrees correctly; they are not shared."
        return "\(head) plain Git instead, \(why). \(tail)"
    }

    static func delegationText(_ reason: DelegateReason, count: Int) -> String {
        let n = count == 1 ? "1 request" : "\(count) requests"
        return "\(n) used plain Git " + delegateWhy(reason) + "."
    }

    static func delegateWhy(_ reason: DelegateReason) -> String {
        switch reason {
        case .forceFlag: return "because --force was used"
        case .resetBranchFlag: return "because the branch was being reset (-B)"
        case .orphanFlag: return "because an orphan branch was requested"
        case .noCheckoutFlag: return "because --no-checkout was used"
        case .sparseCheckout: return "because the repository uses sparse checkout"
        case .partialClone: return "because the repository is a partial clone"
        case .submodules: return "because the repository has submodules"
        case .transformingAttributes: return "because .gitattributes rewrite file contents"
        case .transformingConfig: return "because Git settings rewrite file contents"
        case .postCheckoutHook: return "because a post-checkout hook is set"
        case .hooksUnresolved: return "because Tadpole could not find out which hooks apply"
        case .staleFacts: return "because what Tadpole knew about the repository was out of date"
        case .factsUnavailable: return "because Tadpole could not read the repository's details"
        case .startPointMoved: return "because the starting point had moved"
        case .noSource: return "because no existing worktree was available to copy from"
        case .volumeUnsupported: return "because the disk does not support copy-on-write clones"
        case .volumeUnknown: return "because Tadpole could not tell what the disk supports"
        case .unrecognized: return ""  // never asked: unrecognized reasons are left out of every line (ADR-1.2)
        }
    }
}

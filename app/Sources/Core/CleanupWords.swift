import TadpoleClient

/// Explanations shared by worktree lists. Only the service decides eligibility.
public enum CleanupWords {
    /// "main" from "origin/main"; the service's name for the branch merges are checked against.
    private static func target(_ w: Worktree) -> String {
        let t = w.merge.target ?? "main"
        return t.hasPrefix("origin/") ? String(t.dropFirst("origin/".count)) : t
    }

    /// The service's reasons the Details line lists. "Idle beyond threshold" needs the service to call the worktree
    /// idle: an old recorded time with no answered idle check is not evidence of it (issue #940).
    public static func reasonsText(_ w: Worktree) -> String {
        w.cleanup.reasons.filter { $0 != .idleBeyondThreshold || w.activity.state == .idle }
            .map { PlainWords.cleanupReason($0, mergeTarget: w.merge.target) }
            .joined(separator: ", ")
    }

    /// One line from the facts: whether it is merged, whether it has uncommitted changes, how long it has been idle.
    /// It says "idle" only when the service does; any other age is history and stays out (issue #940).
    public static func why(_ w: Worktree) -> String {
        var parts: [String] = []
        switch w.merge.state {
        case .included: parts.append("Merged into \(target(w))")
        case .notConfirmed: parts.append("Merge not confirmed against \(target(w))")
        case .unknown: parts.append("Can't tell if it is merged")
        }
        switch w.localChanges.state {
        case .clean: parts.append("clean")
        case .changes: parts.append("has uncommitted changes")
        case .unknown: break
        }
        if w.cleanup.reasons.contains(.recentlyActive) {
            parts.append("used recently")
        } else if let d = w.activity.inactiveDays {
            switch w.activity.state {
            case .idle: parts.append("idle \(d) day\(d == 1 ? "" : "s")")
            case .active: parts.append("used recently")
            // History, not a claim, and `d` counts elapsed days, not calendar ones: the Last active column on the
            // same row words it by the row's clock, so the sentence adds no second age.
            case .unknown: break
            }
        }
        return parts.joined(separator: ", ")
    }

    /// Why a worktree cannot be selected, in a few plain words: at most two reasons, the most important first.
    /// What can be selected is the service's decision; this only says why it said no.
    public static func blockedReason(_ w: Worktree) -> String {
        let r = w.cleanup.reasons
        var out: [String] = []
        if w.protections.contains(.main) || w.kind == .main { out.append("Main checkout") }
        else if w.protections.contains(.locked) || r.contains(.protected) { out.append("Locked") }
        if r.contains(.busy) { out.append("In use or just changed") }
        if r.contains(.localData) || w.localChanges.state == .changes { out.append("Has uncommitted changes") }
        if r.contains(.commitsAtRisk) { out.append("Has commits that exist nowhere else") }
        if r.contains(.recentlyActive) { out.append("Used recently") }
        if r.contains(.integrationUnconfirmed) { out.append("Merge not confirmed against \(target(w))") }
        if r.contains(.integrationUnknown) { out.append("Can't tell if it is merged") }
        // `activity_unknown` also means the service has a last-used time but could not answer whether the worktree is
        // in use now. Never call the time unknown beside a column that shows it (issue #970).
        if r.contains(.activityUnknown) {
            out.append(PlainWords.lastActive(w.activity).text == "Unknown" ? "Can't tell when it was last used" : "Can't tell if it is in use")
        }
        if r.contains(.unavailable) { out.append("A check could not finish") }
        if r.contains(.newBranchAtOldCommit) { out.append("New branch with no work of its own yet") }
        guard !out.isEmpty else { return "Not ready to remove" }
        let first = out.prefix(2).map { $0 }
        return ([first[0]] + first.dropFirst().map { $0.prefix(1).lowercased() + $0.dropFirst() }).joined(separator: ", ")
    }
}

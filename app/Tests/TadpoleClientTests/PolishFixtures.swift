import Foundation

/// Realistic daemon replies for the UI-POLISH-1 render harness: one repository with 22 worktrees,
/// long branch names, measured and unmeasured space, a mix of coverage and cleanup states. The
/// shapes come from the live daemon (read only, 2026-12-08); every path and id is made up.
enum PolishFixtures {
    static let repoId = "repo_polish1"
    static let volumeId = "vol_polish1"

    static func golden(_ name: String) -> [String: Any] {
        let data = try! Data(contentsOf: TestDaemon.goldenDir.appendingPathComponent("\(name).response.json"))
        let doc = try! JSONSerialization.jsonObject(with: data) as! [String: Any]
        return doc["result"] as! [String: Any]
    }

    static var volume: [String: Any] { [
        "id": volumeId, "mount_path": "/System/Volumes/Data", "online": true, "apfs": true, "free_bytes": 279_800_000_000,
    ] }

    static let repoNames = ["tadpole", "forage", "acme-web", "docs-site", "mobile-app", "data-tools", "infra", "playground"]

    /// A second disk; repositories from the third on live there.
    static func fastVolume(online: Bool) -> [String: Any] {
        ["id": "vol_fast", "mount_path": "/Volumes/Fast", "online": online, "apfs": true,
         "free_bytes": online ? 40_000_000_000 : NSNull()]
    }

    /// Made-up long names, for the popover's narrowest case: a name that has to share its line.
    static let longRepoNames = ["customer-billing-reconciliation-service", "design-system-tokens-and-icons"]

    static func repos(count: Int = 21, repos: Int = 1, paused: Bool = false, fast: Bool? = nil,
                      names: [String] = repoNames) -> [String: Any] {
        let volumes: [[String: Any]] = fast.map { [volume, fastVolume(online: $0)] } ?? [volume]
        if repos == 0 { return ["repos": [], "volumes": volumes] }
        let list = (0..<repos).map { i -> [String: Any] in
            let counts: [String: Any] = [
                "worktrees": count, "managed": 11, "pending": 0, "missed": i == 0 ? 4 : 0, "unmanaged": 6, "unknown": 0,
                "needs_review": i == 0 ? 4 : 0, "ready_to_remove": i == 1 ? 2 : 0,
            ]
            let name = names[i % names.count]
            return [
                "id": i == 0 ? repoId : "\(repoId)_\(i)", "display_name": name,
                "common_dir": "/Users/dev/repos/\(name)/.git", "primary_path": "/Users/dev/repos/\(name)",
                "volume_id": fast != nil && i >= 2 ? "vol_fast" : volumeId, "backend": "clone",
                "management": paused && i == 0 ? "paused" : "enabled",
                "availability": fast == false && i >= 2 ? "volume_offline" : "available", "counts": counts, "merge_target": NSNull(), "inactivity_days_override": NSNull(),
            ]
        }
        return ["repos": list, "volumes": volumes]
    }

    static func status(attention: Int = 4, repos: Int = 1, kinds: Bool = false) -> [String: Any] {
        var r = golden("diagnostics.status")
        r["volumes"] = [volume]
        r["counts"] = ["repos": repos, "worktrees": repos == 0 ? 0 : 22, "managed": 11, "pending": 0, "missed": 4,
                       "unmanaged": 6, "unknown": 0]
        var items = (0..<attention).map { i in
            ["kind": "missed_coverage", "repo_id": repoId, "worktree_id": "wt_polish\(i + 1)", "volume_id": NSNull()] as [String: Any]
        }
        if kinds {
            items.append(["kind": "low_space", "repo_id": NSNull(), "worktree_id": NSNull(), "volume_id": volumeId])
            items.append(["kind": "repo_moved", "repo_id": repoId, "worktree_id": NSNull(), "volume_id": NSNull()])
            items.append(["kind": "daemon_trouble", "repo_id": NSNull(), "worktree_id": NSNull(), "volume_id": NSNull()])
        }
        r["attention"] = items
        r["launchers"] = [
            ["launcher": "orchestrator", "coverage": ["state": "managed", "reason": NSNull()]],
            ["launcher": "claude_cli", "coverage": ["state": "missed", "reason": NSNull()]],
            ["launcher": "plain_terminal", "coverage": ["state": "pending", "reason": "busy_process"]],
        ]
        r["delegations"] = [["repo_id": repoId, "reason": "start_point_moved", "count": 2]]
        return r
    }

    static var branches: [String] { [
        "ao/restage-shim/restage-doc", "ao/index-refresh/root", "ao/wire-app-screens/app-wire-2",
        "ao/tadpole-168/root", "ao/restage-tadpole-3/root", "ao/swift-jvm-gate/g1e-swift-jvm",
    ] }

    /// (coverage, changes, group, reclaim, private, shared, unmeasurable files)
    static var kinds: [(String, String, String, Int, Int, Int, Int)] { [
        ("missed", "clean", "needs_review", 3_600_000_000, 3_600_000_000, 127_000, 297),
        ("unmanaged", "changes", "needs_review", 577_800_000, 577_800_000, 13_300_000, 19),
        ("unmanaged", "changes", "needs_review", 3_000_000_000, 3_000_000_000, 0, 265),
        ("managed", "clean", "needs_review", 24_700_000, 24_700_000, 0, 2),
        ("missed", "clean", "current", 105_900_000, 105_900_000, 127_000, 11),
        ("managed", "changes", "current", 1_800_000_000, 1_800_000_000, 0, 0),
        ("managed", "clean", "ready_to_remove", 310_000_000, 310_000_000, 40_000_000, 0),
        ("managed", "clean", "current", 0, 0, 0, 0),
    ] }

    static func worktree(_ i: Int) -> [String: Any] {
        var template = (golden("worktrees.list")["worktrees"] as! [[String: Any]])[1]
        if i == 0 {
            template = (golden("worktrees.list")["worktrees"] as! [[String: Any]])[0]
            template["id"] = "wt_polish0"
            template["repo_id"] = repoId
            template["path"] = "/Users/dev/repos/tadpole"
            return template
        }
        let k = kinds[(i - 1) % kinds.count]
        let base = branches[(i - 1) % branches.count]
        template["id"] = "wt_polish\(i)"
        template["repo_id"] = repoId
        template["path"] = "/Users/dev/.ao/data/worktrees/tadpole/tadpole-\(100 + i)"
        template["branch"] = i <= branches.count ? base : "\(base)-\(i)"
        if i % 9 == 0 {  // a detached HEAD: no branch, its own head
            template["branch"] = NSNull()
            template["detached"] = true
            template["head"] = String(format: "%07x", 0x4f2a91c + i) + "0123456789abcdef0123456789abcdef0"
        }
        if i == 4 { template["presence"] = "missing" }
        if i == 6 { template["presence"] = "volume_offline" }
        template["coverage"] = ["state": k.0, "reason": NSNull()]
        template["local_changes"] = [
            "state": k.1, "staged": false, "unstaged": k.1 == "changes", "untracked": k.1 == "changes", "ignored": false,
        ] as [String: Any]
        template["cleanup"] = ["group": k.2, "reasons": k.2 == "ready_to_remove"
            ? ["idle_beyond_threshold", "integration_confirmed"]
            : (i % 7 == 0 ? ["activity_unknown", "integration_unconfirmed"] : ["idle_beyond_threshold", "integration_unconfirmed"] + (k.1 == "changes" ? ["local_data"] : []))]
        // Merge and activity that agree with the group, so a picture reads the way real data would.
        let ready = k.2 == "ready_to_remove"
        template["merge"] = ["state": ready ? "included" : "not_confirmed", "target": "origin/main",
                             "checked_at": "2026-12-08T10:00:00Z", "stale": false] as [String: Any]
        if i % 7 == 0 {
            template["activity"] = ["state": "unknown", "last_observed": NSNull(), "inactive_days": NSNull()] as [String: Any]
        } else {
            let days = 2 + i * 6
            template["activity"] = [
                "state": "idle",
                "last_observed": ISO8601DateFormatter().string(from: Date().addingTimeInterval(-Double(days) * 86_400)),
                "inactive_days": days,
            ] as [String: Any]
        }
        if i == 3 { template["path"] = "/Users/dev/.ao/data/worktrees/tadpole/a-very-long-folder-name-for-a-worktree-that-keeps-going-\(100 + i)" }
        template["space"] = [
            "shared_bytes": k.5, "private_bytes": k.4, "estimated_reclaimable_bytes": k.3,
            "unmeasurable": ["files": k.6, "allocated_upper_bound_bytes": k.6 * 4096],
        ] as [String: Any]
        return template
    }

    static func worktrees(count: Int = 22) -> [String: Any] { ["worktrees": (0..<count).map(worktree)] }

    static func cleanup(ready: Bool = true) -> [String: Any] {
        let list = (1..<22).map(worktree)
        let candidates = list.map { w -> [String: Any] in
            let group = (w["cleanup"] as! [String: Any])["group"] as! String
            return ["worktree": w, "selectable": group == "ready_to_remove"]
        }
        return ["generated_at": "2026-12-08T22:00:00Z", "candidates": candidates, "combined_estimate_bytes": 310_000_000]
    }

    static func settings() -> [String: Any] {
        var r = golden("settings.get")
        r["app"] = [
            "inactivity_days": 30, "launch_at_login": false, "notifications": ["attention": true, "cleanup": false],
            "low_space": ["mode": "warn", "volume_minimums": []],
        ] as [String: Any]
        r["repo_overrides"] = []
        return r
    }

    static func handler(repos reposCount: Int = 1, attention: Int = 4, paused: Bool = false, kinds: Bool = false,
                        names: [String] = repoNames) -> TestDaemon.Handler {
        { method in
            switch method {
            case "repos.list": return .result(repos(repos: reposCount, paused: paused, names: names))
            case "diagnostics.status": return .result(status(attention: attention, repos: reposCount, kinds: kinds))
            case "worktrees.list": return .result(worktrees())
            case "cleanup.candidates": return .result(cleanup())
            case "settings.get": return .result(settings())
            default: return TestDaemon.defaultHandler(method)
            }
        }
    }
}

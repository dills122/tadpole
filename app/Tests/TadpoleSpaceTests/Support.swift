import Foundation
import TadpoleClient

func goldenURL(_ name: String, from file: String = #filePath) -> URL {
    var root = URL(fileURLWithPath: file)
    for _ in 0..<4 { root.deleteLastPathComponent() }
    return root.appendingPathComponent("api/golden/\(name)")
}

/// The golden worktrees, with `space` and `presence` replaced, decoded with the real models.
func worktrees(
    space: [String: Int], unmeasurable: (files: Int, upper: Int) = (0, 0), presence: String = "present"
) throws -> [Worktree] {
    let data = try Data(contentsOf: goldenURL("worktrees.list.response.json"))
    var doc = try JSONSerialization.jsonObject(with: data) as! [String: Any]
    var result = doc["result"] as! [String: Any]
    var list = result["worktrees"] as! [[String: Any]]
    var wire: [String: Any] = space
    wire["unmeasurable"] = ["files": unmeasurable.files, "allocated_upper_bound_bytes": unmeasurable.upper]
    for i in list.indices {
        list[i]["space"] = wire
        list[i]["presence"] = presence
    }
    result["worktrees"] = list
    doc["result"] = result
    let coded = try JSONSerialization.data(withJSONObject: doc)
    return try TadpoleCoding.makeDecoder().decode(RPCResponse<WorktreesListResult>.self, from: coded).result.worktrees
}

/// One worktree per entry of `spaces`, each with its own space, ids `wt_0`, `wt_1`, ... and branches `b0`, `b1`, ...
func worktrees(spaces: [[String: Int]]) throws -> [Worktree] {
    let data = try Data(contentsOf: goldenURL("worktrees.list.response.json"))
    var doc = try JSONSerialization.jsonObject(with: data) as! [String: Any]
    var result = doc["result"] as! [String: Any]
    let template = (result["worktrees"] as! [[String: Any]])[0]
    result["worktrees"] = spaces.enumerated().map { i, space -> [String: Any] in
        var w = template
        var wire: [String: Any] = space
        wire["unmeasurable"] = ["files": 0, "allocated_upper_bound_bytes": 0]
        w["space"] = wire
        w["id"] = "wt_\(i)"
        w["branch"] = "b\(i)"
        w["presence"] = "present"
        return w
    }
    doc["result"] = result
    return try TadpoleCoding.makeDecoder().decode(
        RPCResponse<WorktreesListResult>.self, from: JSONSerialization.data(withJSONObject: doc)).result.worktrees
}

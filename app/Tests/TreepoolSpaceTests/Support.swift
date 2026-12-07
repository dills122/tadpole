import Foundation
import TreepoolClient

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
    return try TreepoolCoding.makeDecoder().decode(RPCResponse<WorktreesListResult>.self, from: coded).result.worktrees
}

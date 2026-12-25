/// The commit alone cannot tell two checkouts with no branch apart (#973), so each also says its folder, with as many
/// parents as it takes to be unlike every other one at the same commit (#986).
public enum DetachedFolders {
    /// The folder ending of each checkout, by id. A whole path that still ends another one starts with "/".
    public static func endings(_ checkouts: [(id: String, commit: String, path: String)]) -> [String: String] {
        let split = checkouts.map { (id: $0.id, commit: $0.commit, parts: $0.path.split(separator: "/")) }
        func ending(_ commit: String, _ parts: [Substring], _ count: Int) -> String {
            "\(commit)/\(parts.suffix(count).joined(separator: "/"))"
        }
        // How many at each commit end in the same folders. One pass: a list is worded again at every scan step.
        var seen: [String: Int] = [:]
        for c in split {
            for count in stride(from: 1, through: c.parts.count, by: 1) {
                seen[ending(c.commit, c.parts, count), default: 0] += 1
            }
        }
        var endings: [String: String] = [:]
        for c in split {
            func shared(_ count: Int) -> Bool { seen[ending(c.commit, c.parts, count), default: 0] > 1 }
            var count = 1
            while count < c.parts.count, shared(count) { count += 1 }
            // Still shared means this whole path ends another one: it is shown from the root.
            endings[c.id] = (shared(count) ? "/" : "") + c.parts.suffix(count).joined(separator: "/")
        }
        return endings
    }
}

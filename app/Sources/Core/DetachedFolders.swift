/// The commit alone cannot tell two checkouts with no branch apart (#973), so each also says its folder, with as many
/// parents as it takes to be unlike every other one at the same commit (#986).
public enum DetachedFolders {
    /// The folder ending of each checkout, by id. A whole path that still ends another one starts with "/".
    public static func endings(_ checkouts: [(id: String, commit: String, path: String)]) -> [String: String] {
        [:]
    }
}

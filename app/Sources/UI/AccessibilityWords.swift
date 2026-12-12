/// Explicit state words for custom disclosure and sort buttons. Native activation stays unchanged.
public enum AccessibilityWords {
    public static func disclosure(_ expanded: Bool) -> String { expanded ? "Expanded" : "Collapsed" }
    public static func sortDirection(selected: Bool, ascending: Bool) -> String {
        selected ? (ascending ? "Ascending" : "Descending") : "Not sorted"
    }
}

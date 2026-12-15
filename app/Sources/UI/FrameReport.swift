import SwiftUI

/// The bounds of named views, for layout tests (hit targets, column widths, where a title ends). Nothing in the app reads
/// it. An anchor, not a geometry reader, so it adds no layout pass and changes no size (the pattern Cleanup's column
/// frames already use, issue #665).
public struct UIFrameReportKey: PreferenceKey {
    public static let defaultValue: [String: Anchor<CGRect>] = [:]
    public static func reduce(value: inout [String: Anchor<CGRect>], nextValue: () -> [String: Anchor<CGRect>]) {
        value.merge(nextValue()) { $1 }
    }
}

public extension View {
    /// Names this view's bounds in `UIFrameReportKey`.
    func uiReportFrame(_ name: String) -> some View {
        anchorPreference(key: UIFrameReportKey.self, value: .bounds) { [name: $0] }
    }
}

import SwiftUI

public extension View {
    /// Quiet feedback after a successful list read. Kept below the list during a failed refresh.
    func updatedAt(_ date: Date?) -> some View {
        VStack(alignment: .leading, spacing: UISpacing.betweenRows) {
            self
            if let date {
                Text("Updated \(date.formatted(date: .omitted, time: .shortened))").uiExplanation()
            }
        }
    }
}

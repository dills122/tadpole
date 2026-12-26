import SwiftUI
import TadpoleCleanup
import TadpoleClient
import TadpoleUI

/// Why Cleanup has nothing to say about a repository: the service does not look at a paused one or one on a disk that
/// is not connected, and answers with an empty list, which must not read as "Nothing to clean up". Pure.
struct RepositoryNotice: Equatable {
    let symbol: String
    let title: String
    let message: String

    /// Nil when the service looks at the repository. The disk comes first: resuming alone would not help.
    static func make(management: Management, availability: Availability) -> RepositoryNotice? {
        if availability == .volumeOffline {
            return RepositoryNotice(
                symbol: "externaldrive.badge.xmark", title: "Disk offline",
                message: "Tadpole cannot check this repository until its disk is connected again.")
        }
        if management == .paused {
            return RepositoryNotice(
                symbol: "pause.circle", title: "Cleanup is paused",
                message: "Tadpole does not look for anything to clean up in a paused repository. "
                    + "To resume it, open the … menu on its row in the Overview.")
        }
        return nil
    }
}

/// The Cleanup screen of the open repository, or the notice in its place. A removal sheet is the window's, not this
/// view's, so it stays up whichever of the two is shown.
struct CleanupSection: View {
    let model: CleanupModel
    let notice: RepositoryNotice?

    var body: some View {
        Group {
            if let notice {
                EmptyStateView(symbol: notice.symbol, title: notice.title, message: notice.message)
                    .presenceMark("cleanupNotice")
            } else {
                CleanupView(model: model)
            }
        }
        // The list in hand was read while the service was not looking. Returning from another section reads anyway;
        // this covers a repository resumed or reconnected while Cleanup stays open.
        .onChange(of: notice == nil) { _, isGone in
            if isGone { Task { await model.refresh() } }
        }
    }
}

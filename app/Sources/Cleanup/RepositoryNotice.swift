import TadpoleClient

/// Why Cleanup has nothing to list for a repository: the service does not look at a paused one or one on a disk that
/// is not connected, and answers with an empty list, which must not read as "Nothing to clean up". It is wording for
/// an empty list only: rows the service returned are always shown. Pure.
public struct RepositoryNotice: Equatable, Sendable {
    public let symbol: String
    public let title: String
    public let message: String

    /// Nil when the service looks at the repository. The disk comes first: resuming alone would not help.
    public static func make(management: Management, diskOffline: Bool) -> RepositoryNotice? {
        if diskOffline {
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

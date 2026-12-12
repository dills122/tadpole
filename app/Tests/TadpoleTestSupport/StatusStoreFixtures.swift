import Foundation
import TadpoleClient
import TadpoleCore

extension StatusStore {
    /// A store the service has already answered (the handshake), that cannot be asked again: a screen under test reads
    /// the status from it and never reaches a daemon.
    @MainActor
    public static func seeded(_ status: StatusResult) -> StatusStore {
        let store = StatusStore(reader: { throw ClientError.notConnected })
        store.connectionChanged(.connected(status))
        return store
    }

    /// The golden `diagnostics.status`, optionally edited, as a seeded store.
    @MainActor
    public static func seededFromGolden(edit: (inout [String: Any]) -> Void = { _ in }) throws -> StatusStore {
        seeded(try TadpoleTestSupport.golden("diagnostics.status", edit: edit))
    }

    /// A store nothing has answered yet (the service is away), that cannot be asked.
    @MainActor
    public static func unanswered() -> StatusStore {
        StatusStore(reader: { throw ClientError.notConnected })
    }
}

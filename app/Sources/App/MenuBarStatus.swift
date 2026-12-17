import TadpoleClient

/// The status item's spoken value. The artwork changes only by the update dot; words expose the current state.
enum MenuBarStatus {
    /// `update`: the footer's words when an update waits for the person (the menu bar dot, #909); it is said first.
    static func value(connection: ConnectionState, attention: Int, busy: Bool, update: String? = nil) -> String {
        let main = core(connection: connection, attention: attention, busy: busy)
        guard let update else { return main }
        return "\(update); \(main.prefix(1).lowercased())\(main.dropFirst())"
    }

    private static func core(connection: ConnectionState, attention: Int, busy: Bool) -> String {
        if busy { return "Setting up or removing something" }
        let service: String
        switch connection {
        case .connected: service = "Service is running"
        case .connecting: service = "Connecting to the service"
        case .registryUnavailable: service = "Service is running; its list is unavailable"
        case .incompatible: service = "The app and service need matching versions"
        case .idle, .daemonDown: service = "Service is not connected"
        }
        guard attention > 0 else { return service }
        return "\(attention) \(attention == 1 ? "item needs" : "items need") a look; \(service.prefix(1).lowercased())\(service.dropFirst())"
    }
}

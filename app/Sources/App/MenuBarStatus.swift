import TadpoleClient

/// The status item's spoken value. Artwork stays static; words expose the current state.
enum MenuBarStatus {
    static func value(connection: ConnectionState, attention: Int, busy: Bool) -> String {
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

import TadpoleClient

extension AttentionItem {
    /// The group this item belongs to. The Attention page draws one line per group and the sidebar badge counts groups,
    /// so both read this one key and cannot disagree.
    ///
    /// The service sends a `volume_offline` item for each repository on an unplugged disk and a `daemon_trouble` item
    /// for the service as well as one for a repository whose state could not be moved. A disk is one group however many
    /// repositories sit on it, and the service's trouble is one group. Other kinds group by repository.
    public var groupKey: String {
        switch kind {
        case .lowSpace, .volumeOffline: return "\(kind.rawValue):\(volumeId ?? "")"
        case .daemonTrouble: return kind.rawValue
        default: return "\(kind.rawValue):\(repoId ?? "")"
        }
    }
}

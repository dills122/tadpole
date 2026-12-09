import Foundation
import TadpoleRepos

/// Fixed-format UTC timestamps ("2026-12-05 14:30 UTC"), independent of the user's locale
/// and time zone so snapshots are stable. Falls back to the daemon's raw text.
public enum TimestampFormat {
    public static func string(_ iso: String) -> String {
        guard let date = PlainWords.date(iso) else { return iso }
        return PlainWords.utc(date)
    }
}

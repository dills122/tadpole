import Foundation

/// Decimal byte sizes ("182.4 GB"), the way Finder reports free space. Fixed format,
/// independent of the user's locale, so snapshots are stable.
public enum ByteFormat {
    private static let units = ["B", "KB", "MB", "GB", "TB", "PB"]

    public static func string(_ bytes: Int) -> String {
        var value = Double(max(bytes, 0))
        var unit = 0
        while unit < units.count - 1, value >= 1000 {
            value /= 1000
            unit += 1
        }
        // 999.96 KB prints as "1000.0 KB"; carry to the next unit instead.
        if unit > 0, unit < units.count - 1, (value * 10).rounded() / 10 >= 1000 {
            value /= 1000
            unit += 1
        }
        if unit == 0 { return "\(max(bytes, 0)) B" }
        return String(format: "%.1f %@", locale: Locale(identifier: "en_US_POSIX"), value, units[unit])
    }
}

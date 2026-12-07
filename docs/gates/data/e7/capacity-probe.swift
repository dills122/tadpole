import Foundation
for p in CommandLine.arguments.dropFirst() {
  let u = URL(fileURLWithPath: p)
  let k: Set<URLResourceKey> = [.volumeAvailableCapacityKey, .volumeAvailableCapacityForImportantUsageKey, .volumeAvailableCapacityForOpportunisticUsageKey, .volumeTotalCapacityKey]
  let v = try! u.resourceValues(forKeys: k)
  print(p, "avail", v.volumeAvailableCapacity ?? -1, "important", v.volumeAvailableCapacityForImportantUsage ?? -1, "opportunistic", v.volumeAvailableCapacityForOpportunisticUsage ?? -1, "total", v.volumeTotalCapacity ?? -1)
}

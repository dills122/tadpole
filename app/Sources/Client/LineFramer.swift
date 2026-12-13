import Foundation

/// Cuts the bytes of a socket into newline-ended lines (ADR-4, swift-arch WP5).
///
/// Each byte is looked at once, when it arrives: the scan starts at the new bytes and never at the front of what is
/// already held, so one reply of any length costs time in proportion to its size (the old loop searched the whole
/// held line again for every 64 KiB chunk: 8 MiB took 1.75 s, and a 16 MiB line about a minute [measured]).
///
/// A line longer than `maxLineBytes` is not kept. Its first bytes are handed on (`tooLarge`) so the caller can tell
/// which request it answered, the rest is thrown away as it arrives, and the next line starts clean. Memory holds at
/// most one line of `maxLineBytes`, whatever the peer sends.
struct LineFramer {
    enum Frame: Equatable {
        /// One whole line without its newline. Empty lines are dropped.
        case line(Data)
        /// A line over the cap, ended by its newline. `head` is its first bytes only.
        case tooLarge(head: Data)
    }

    /// How many bytes of an oversize line are kept to find its request id.
    static let headBytes = 128

    let maxLineBytes: Int
    /// The start of a line that has not ended yet. Never longer than `maxLineBytes`.
    private var held = Data()
    /// True while the rest of an oversize line is thrown away; `head` is what was kept of its start.
    private var discarding = false
    private var head = Data()
    /// Bytes looked at for a newline, over the life of the framer. A test bounds it by the bytes fed: a rescan of held
    /// bytes would make it grow faster than the input.
    private(set) var bytesScanned = 0

    init(maxLineBytes: Int) { self.maxLineBytes = maxLineBytes }

    /// Takes the next bytes of the stream and returns every frame they complete.
    mutating func feed(_ chunk: UnsafeRawBufferPointer) -> [Frame] {
        var frames: [Frame] = []
        var start = 0
        while start < chunk.count {
            let rest = UnsafeRawBufferPointer(rebasing: chunk[start...])
            let newline = memchr(rest.baseAddress!, 0x0A, rest.count)
            let end = newline.map { rest.baseAddress!.distance(to: UnsafeRawPointer($0)) } ?? rest.count
            bytesScanned += newline == nil ? rest.count : end + 1
            let piece = UnsafeRawBufferPointer(rebasing: rest[..<end])
            let ended = newline != nil
            start += end + (ended ? 1 : 0)

            if discarding {
                if ended {
                    discarding = false
                    frames.append(.tooLarge(head: head))
                    head = Data()
                }
                continue
            }
            if held.count + piece.count > maxLineBytes {
                head = Data((held + Data(piece.prefix(Self.headBytes))).prefix(Self.headBytes))
                held = Data()
                if ended {
                    frames.append(.tooLarge(head: head))
                    head = Data()
                } else {
                    discarding = true
                }
                continue
            }
            if !ended {
                held.append(contentsOf: piece)
                continue
            }
            if held.isEmpty {
                if !piece.isEmpty { frames.append(.line(Data(piece))) }
            } else {
                held.append(contentsOf: piece)
                frames.append(.line(held))
                held = Data()
            }
        }
        return frames
    }

    /// The id of the request an oversize reply answered, read from the start of the line. The daemon writes `id` first
    /// (`{"id":7,"jsonrpc":...`); nil when the head holds no id, so the caller cannot tell which request it was.
    static func requestId(inHead head: Data) -> Int? {
        let key = Array(#""id":"#.utf8)
        let bytes = Array(head)
        guard bytes.count > key.count else { return nil }
        for i in 0...(bytes.count - key.count) where bytes[i..<(i + key.count)].elementsEqual(key) {
            var j = i + key.count
            var value = 0
            var digits = 0
            while j < bytes.count, bytes[j] >= 0x30, bytes[j] <= 0x39, digits < 15 {
                value = value * 10 + Int(bytes[j] - 0x30)
                j += 1
                digits += 1
            }
            return digits > 0 ? value : nil
        }
        return nil
    }
}

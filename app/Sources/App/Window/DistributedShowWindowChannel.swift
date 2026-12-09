import Foundation

/// The real channel: distributed notifications, which need no entitlement and no sandbox
/// exception for a plain (unsandboxed) app. The messages carry only the launch's random
/// nonce, as the notification's `object`. Posted with `deliverImmediately`, and listened to
/// with the same behaviour, because an accessory app is usually inactive and the default would
/// hold the message back. [unverified] on a real Mac.
public final class DistributedShowWindowChannel: ShowWindowChannel {
    private let requestName: Notification.Name
    private let ackName: Notification.Name

    /// The distributed-notification namespace of the real app (not a bundle id).
    public static let defaultNamespace = "io.github.dills122.tadpole.showWindow"

    /// `namespace` is for tests: a unique one means a real running Tadpole never hears them.
    public init(namespace: String = DistributedShowWindowChannel.defaultNamespace) {
        requestName = Notification.Name(namespace + ".request")
        ackName = Notification.Name(namespace + ".ack")
    }

    public func send(_ message: ShowWindowMessage) {
        let (name, nonce): (Notification.Name, String)
        switch message {
        case .request(let n): (name, nonce) = (requestName, n)
        case .ack(let n): (name, nonce) = (ackName, n)
        }
        DistributedNotificationCenter.default().postNotificationName(
            name, object: nonce, userInfo: nil, deliverImmediately: true)
    }

    public func listen(_ handler: @escaping @Sendable (ShowWindowMessage) -> Void) -> ChannelSubscription {
        let receiver = Receiver(handler: handler)
        let center = DistributedNotificationCenter.default()
        center.addObserver(
            receiver, selector: #selector(Receiver.request(_:)), name: requestName, object: nil,
            suspensionBehavior: .deliverImmediately)
        center.addObserver(
            receiver, selector: #selector(Receiver.ack(_:)), name: ackName, object: nil,
            suspensionBehavior: .deliverImmediately)
        return ChannelSubscription { center.removeObserver(receiver) }
    }

    // Sendable: an NSObject subclass cannot be checked; it holds one `let` @Sendable handler and no other state.
    private final class Receiver: NSObject, @unchecked Sendable {
        let handler: @Sendable (ShowWindowMessage) -> Void
        init(handler: @escaping @Sendable (ShowWindowMessage) -> Void) { self.handler = handler }

        @objc func request(_ note: Notification) {
            if let nonce = note.object as? String { handler(.request(nonce: nonce)) }
        }

        @objc func ack(_ note: Notification) {
            if let nonce = note.object as? String { handler(.ack(nonce: nonce)) }
        }
    }
}

extension StartupEnvironment {
    /// The real environment: the real lock, the real channel, stdout and stderr, and a run loop
    /// that turns while it waits.
    /// The process name Activity Monitor shows; the bundle's `CFBundleExecutable`.
    public static let defaultProgram = "TadpoleMenuBar"

    public static func real(program: String = StartupEnvironment.defaultProgram) -> StartupEnvironment {
        StartupEnvironment(
            program: program, acquireLock: { InstanceLock.acquire() }, channel: DistributedShowWindowChannel(),
            out: { FileHandle.standardOutput.write(Data($0.utf8)) },
            err: { FileHandle.standardError.write(Data($0.utf8)) },
            wait: { RunLoop.current.run(until: Date().addingTimeInterval($0)) },
            nonce: { UUID().uuidString }, timeout: 3, interval: 0.25)
    }
}

import Foundation

// One Tadpole menu bar app at a time, and a way to ask it for its window when its icon is
// hidden (issue #263, docs/design/app-ui.md 4.11). Everything in this file is pure or uses
// the file system and a channel it is given; the real channel is in
// `DistributedShowWindowChannel`. No entitlement is needed.

// MARK: Lock

/// An exclusive `flock` on a file under `~/Library/Application Support/Treepool/`. The running
/// app holds it; the system releases it when the process ends, so it is never stale.
public final class InstanceLock: @unchecked Sendable {
    public enum Outcome {
        case acquired(InstanceLock)
        /// Another copy holds it: it is running.
        case alreadyHeld
        /// The lock file could not be created or opened. The app starts without the guarantee.
        case unavailable(String)
    }

    private let descriptor: Int32

    private init(descriptor: Int32) { self.descriptor = descriptor }

    deinit { close(descriptor) }

    public static func defaultURL() -> URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/Treepool/tray.lock")
    }

    public static func acquire(at url: URL = defaultURL()) -> Outcome {
        do {
            try FileManager.default.createDirectory(
                at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        } catch {
            return .unavailable("\(url.deletingLastPathComponent().path): \(error.localizedDescription)")
        }
        let fd = open(url.path, O_CREAT | O_RDWR | O_CLOEXEC, 0o600)
        guard fd >= 0 else { return .unavailable("\(url.path): \(String(cString: strerror(errno)))") }
        if flock(fd, LOCK_EX | LOCK_NB) == 0 { return .acquired(InstanceLock(descriptor: fd)) }
        let code = errno
        close(fd)
        return code == EWOULDBLOCK ? .alreadyHeld : .unavailable("\(url.path): \(String(cString: strerror(code)))")
    }
}

// MARK: Channel and handshake

public enum ShowWindowMessage: Equatable, Sendable {
    /// "Open your window." `nonce` is chosen by the asking launch.
    case request(nonce: String)
    /// "I got request `nonce` and am opening it."
    case ack(nonce: String)
}

/// Keeps a listener alive; cancels it when released.
public final class ChannelSubscription: @unchecked Sendable {
    private let onCancel: @Sendable () -> Void
    public init(onCancel: @escaping @Sendable () -> Void) { self.onCancel = onCancel }
    deinit { onCancel() }
}

public protocol ShowWindowChannel: Sendable {
    func send(_ message: ShowWindowMessage)
    /// Every message from any process, including this one's own. The handler may run on any
    /// thread; the real channel uses the main thread.
    func listen(_ handler: @escaping @Sendable (ShowWindowMessage) -> Void) -> ChannelSubscription
}

/// The running copy's side: answers each request once and asks for the window.
public final class ShowWindowHost: @unchecked Sendable {
    private let lock = NSLock()
    private var handled: Set<String> = []
    private var subscription: ChannelSubscription?

    public init(channel: ShowWindowChannel, onShowWindow: @escaping @Sendable () -> Void) {
        subscription = channel.listen { [weak self] message in
            guard let self, case .request(let nonce) = message else { return }
            // The asking launch repeats itself until it hears back; acknowledge every time,
            // open only once.
            channel.send(.ack(nonce: nonce))
            let first = self.lock.withLock { self.handled.insert(nonce).inserted }
            if first { onShowWindow() }
        }
    }
}

/// The second launch's side.
public enum ShowWindowClient {
    private final class Flag: @unchecked Sendable {
        private let lock = NSLock()
        private var _set = false
        var isSet: Bool { lock.withLock { _set } }
        func set() { lock.withLock { _set = true } }
    }

    /// Asks the running copy for its window and waits for its acknowledgement. Repeats the
    /// request every `interval` seconds (the other copy may only just be listening) until
    /// `timeout`. `wait` must let the run loop turn: the real one runs it, because
    /// distributed notifications arrive through it.
    public static func signal(
        channel: ShowWindowChannel, nonce: String, timeout: TimeInterval, interval: TimeInterval,
        wait: (TimeInterval) -> Void
    ) -> Bool {
        let answered = Flag()
        let subscription = channel.listen { message in
            if case .ack(let n) = message, n == nonce { answered.set() }
        }
        defer { _ = subscription }
        var waited: TimeInterval = 0
        while waited < timeout {
            channel.send(.request(nonce: nonce))
            if answered.isSet { return true }
            wait(interval)
            waited += interval
            if answered.isSet { return true }
        }
        return false
    }
}

// MARK: Startup decision

public struct StartupEnvironment {
    public var program: String
    public var acquireLock: () -> InstanceLock.Outcome
    public var channel: ShowWindowChannel
    public var out: (String) -> Void
    public var err: (String) -> Void
    public var wait: (TimeInterval) -> Void
    public var nonce: () -> String
    public var timeout: TimeInterval
    public var interval: TimeInterval

    public init(
        program: String, acquireLock: @escaping () -> InstanceLock.Outcome, channel: ShowWindowChannel,
        out: @escaping (String) -> Void, err: @escaping (String) -> Void,
        wait: @escaping (TimeInterval) -> Void, nonce: @escaping () -> String,
        timeout: TimeInterval, interval: TimeInterval
    ) {
        self.program = program
        self.acquireLock = acquireLock
        self.channel = channel
        self.out = out
        self.err = err
        self.wait = wait
        self.nonce = nonce
        self.timeout = timeout
        self.interval = interval
    }
}

public struct StartupSession {
    /// `--show-window` was given: open the window after the first load.
    public let showWindow: Bool
    /// Held for the life of the process. Nil when the lock file could not be used.
    public let lock: InstanceLock?
}

public enum StartupResult {
    /// Leave the process now with this status.
    case exit(Int32)
    /// Carry on and start the app.
    case proceed(StartupSession)
}

public enum Startup {
    public static func run(arguments: [String], environment env: StartupEnvironment) -> StartupResult {
        switch LaunchArguments.parse(arguments) {
        case .help:
            env.out(LaunchArguments.usage(program: env.program))
            return .exit(0)
        case .invalid(let flag):
            env.err("\(env.program): unknown option \(flag)\n\n" + LaunchArguments.usage(program: env.program))
            return .exit(2)
        case .run(let showWindow):
            switch env.acquireLock() {
            case .acquired(let lock):
                return .proceed(StartupSession(showWindow: showWindow, lock: lock))
            case .unavailable(let why):
                env.err("\(env.program): could not use the single-instance lock (\(why)); starting anyway.\n")
                return .proceed(StartupSession(showWindow: showWindow, lock: nil))
            case .alreadyHeld:
                let answered = ShowWindowClient.signal(
                    channel: env.channel, nonce: env.nonce(), timeout: env.timeout,
                    interval: env.interval, wait: env.wait)
                if answered {
                    env.out("Tadpole is already running; asked it to open its window.\n")
                    return .exit(0)
                }
                env.err("Tadpole is running but did not answer; its window was not opened. Quit it and start it again.\n")
                return .exit(1)
            }
        }
    }
}

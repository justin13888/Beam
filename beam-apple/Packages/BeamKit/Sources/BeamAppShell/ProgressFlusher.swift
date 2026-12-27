import BeamCore
import BeamFFI
import Foundation

/// Whether the device has a network at all.
public protocol NetworkAvailability: Sendable {
    /// The answer now, then each time it changes.
    func updates() -> AsyncStream<Bool>
}

/// The one owner of draining the core's durable progress queue.
///
/// A position the server could not take -- no network, a server down, a
/// session refused -- is queued by the core rather than lost, and the core
/// sends the queue only when asked. Each server's queue goes to that server
/// with its own session, whichever is active, so this asks on two triggers:
///
/// - **the set of signed-in servers changes**, which covers the launch and a
///   sign-in after a server refused the session;
/// - **a network comes back** after there was none.
///
/// and then keeps asking while the core says something is left. The core's
/// answer names when the next drain could send something, so this waits exactly
/// that long, until the core names no wait or another trigger starts over. The
/// schedule is the core's; this keeps none of its own. Mirrors
/// `ProgressFlusher.kt` in `beam-android`.
@MainActor
public final class ProgressFlusher {
    private enum Event {
        /// Something changed that could let a queued position through.
        case trigger
        /// The wait the drain numbered `after` asked for is over.
        case retry(after: Int)
    }

    private let servers: any ServerRepository
    private let playback: any PlaybackRepository
    private let network: any NetworkAvailability
    private let sleep: @Sendable (Duration) async throws -> Void

    /// Drain through `playback`.
    ///
    /// - Parameter sleep: waits between drains; injected so a test can decide
    ///   when a wait is over.
    public init(
        servers: any ServerRepository,
        playback: any PlaybackRepository,
        network: any NetworkAvailability,
        sleep: @escaping @Sendable (Duration) async throws -> Void = {
            try await Task.sleep(for: $0)
        }
    ) {
        self.servers = servers
        self.playback = playback
        self.network = network
        self.sleep = sleep
    }

    /// Drain through an app's own services.
    public convenience init(services: ServiceContainer) {
        self.init(
            servers: services.servers,
            playback: services.playback,
            network: NetworkPath()
        )
    }

    /// Drain on every trigger, until the calling task is cancelled.
    ///
    /// One drain at a time: a trigger that arrives during one waits for it and
    /// then starts another, and one that arrives during a wait ends the wait.
    public func run() async {
        // Unreadable now is no reason to stop: whichever screen reads the
        // registry next has the core announce it.
        _ = try? await servers.restore()
        let (events, sink) = AsyncStream.makeStream(of: Event.self)
        let signIns = Task { [updates = servers.serverUpdates()] in
            var previous: Set<String> = []
            for await servers in updates {
                let signedIn = Set(servers.filter(\.isAuthenticated).map(\.id))
                if signedIn != previous, !signedIn.isEmpty { sink.yield(.trigger) }
                previous = signedIn
            }
        }
        let connections = Task { [updates = network.updates()] in
            // The first answer is the state at launch, which the signed-in
            // servers already cover.
            var wasAvailable = true
            for await isAvailable in updates {
                if isAvailable, !wasAvailable { sink.yield(.trigger) }
                wasAvailable = isAvailable
            }
        }
        var waiting: Task<Void, Never>?
        defer {
            signIns.cancel()
            connections.cancel()
            waiting?.cancel()
        }

        var drains = 0
        var failures: UInt32 = 0
        for await event in events {
            switch event {
            case .trigger: failures = 0
            case .retry(let drain) where drain != drains: continue
            case .retry: break
            }
            waiting?.cancel()
            drains += 1

            let wait: UInt64?
            do {
                wait = try await playback.drainProgress().retryInSecs
                failures = 0
            } catch {
                // A queue that could not be read backed nothing off, so the
                // core's schedule is asked directly.
                failures += 1
                wait = progressRetryDelaySecs(attempt: failures)
            }
            guard let wait else { continue }
            waiting = Task { [sleep, drains] in
                guard (try? await sleep(.seconds(wait))) != nil else { return }
                sink.yield(.retry(after: drains))
            }
        }
    }
}

extension ServerSummary {
    /// Whether this server holds a session it has not refused.
    var isAuthenticated: Bool {
        if case .authenticated = state { return true }
        return false
    }
}

import BeamFFI
import Foundation
import os

/// The core's one session observer, handed on to everything that follows the
/// server list.
///
/// The core announces the whole list after every change -- a sign-in, a
/// sign-out, a session a server refused on any call -- so no screen has to
/// notice an expiry in its own error path and read the list again.
final class SessionChanges: SessionObserver {
    private struct State {
        /// How many announcements have arrived.
        var generation = 0
        var latest: [ServerSummary] = []
        var subscribers: [UUID: AsyncStream<[ServerSummary]>.Continuation] = [:]
    }

    private let state = OSAllocatedUnfairLock(initialState: State())

    /// Called by the core on whichever thread finished the change, under a lock
    /// of its own: hand the list off, and return.
    func onSessionsChanged(servers: [ServerSummary]) {
        state.withLock { state in
            state.generation += 1
            state.latest = servers
            for subscriber in state.subscribers.values { subscriber.yield(servers) }
        }
    }

    /// The list as it stands, then each one the core announces.
    ///
    /// - Parameter current: reads the list from the core. Called outside the
    ///   lock, since the core may be announcing on another thread and waiting
    ///   for it.
    func updates(
        from current: () -> [ServerSummary]
    ) -> AsyncStream<[ServerSummary]> {
        let (updates, subscriber) = AsyncStream.makeStream(of: [ServerSummary].self)
        let id = UUID()
        let before = state.withLock { $0.generation }
        let listed = current()
        state.withLock { state in
            // Anything announced while the list was being read is newer.
            subscriber.yield(state.generation == before ? listed : state.latest)
            state.subscribers[id] = subscriber
        }
        subscriber.onTermination = { [weak self] _ in
            self?.state.withLock { state in
                state.subscribers[id] = nil
            }
        }
        return updates
    }
}

/// Reads the stored registry once, however many callers ask.
///
/// The core's restore rebuilds every server from what is stored, so a second
/// one would put back a session the server had since refused.
actor StoredRegistry {
    private var reading: Task<Void, any Error>?

    /// Run `read`, unless it has already succeeded or is running.
    func restore(_ read: @escaping @Sendable () async throws -> Void) async throws {
        let task = reading ?? Task { try await read() }
        reading = task
        do {
            try await task.value
        } catch {
            // The keychain may be locked only for now.
            if reading == task { reading = nil }
            throw error
        }
    }
}

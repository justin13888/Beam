import Foundation
import Testing
import os

/// Let other main-actor work run until `condition` holds.
///
/// For work a model starts on its own -- following a stream, reporting after an
/// event -- where there is no one task to await. It yields rather than sleeps,
/// so it costs nothing when the work is ready and is bounded when it never is.
@MainActor
func eventually(
    _ condition: () -> Bool,
    sourceLocation: SourceLocation = #_sourceLocation
) async {
    for _ in 0..<100_000 {
        if condition() { return }
        await Task.yield()
    }
    Issue.record("the condition never held", sourceLocation: sourceLocation)
}

/// Let everything already started run as far as it can.
///
/// Only for asserting that something did *not* happen.
@MainActor
func settle() async {
    for _ in 0..<1_000 { await Task.yield() }
}

/// A `sleep` that ends when the test says so.
final class ManualWaits: Sendable {
    private struct State {
        var asked: [Duration] = []
        var waiting: [UUID: CheckedContinuation<Void, any Error>] = [:]
        var cancelled: Set<UUID> = []
    }

    private let state = OSAllocatedUnfairLock(initialState: State())

    /// No waits yet.
    init() {}

    /// Every wait asked for, in order.
    func asked() -> [Duration] {
        state.withLock { $0.asked }
    }

    /// Wait until `finish()`, or until the task is cancelled.
    func wait(_ duration: Duration) async throws {
        let id = UUID()
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let isCancelled = state.withLock { state in
                    state.asked.append(duration)
                    if state.cancelled.contains(id) { return true }
                    state.waiting[id] = continuation
                    return false
                }
                if isCancelled { continuation.resume(throwing: CancellationError()) }
            }
        } onCancel: {
            let waiting = state.withLock { state in
                state.cancelled.insert(id)
                return state.waiting.removeValue(forKey: id)
            }
            waiting?.resume(throwing: CancellationError())
        }
    }

    /// End every wait under way.
    func finish() {
        let waiting = state.withLock { state in
            defer { state.waiting = [:] }
            return Array(state.waiting.values)
        }
        for continuation in waiting { continuation.resume() }
    }
}

import BeamCore
import BeamFFI
import BeamTesting
import Foundation
import Testing
import os

@testable import BeamAppShell

/// When positions the server could not take are sent again.
@MainActor
@Suite("Progress flusher")
struct ProgressFlusherTests {
    private let servers = FakeServerRepository()
    private let playback = FakePlaybackRepository()
    private let network = SwitchedNetwork()
    private let waits = ManualWaits()

    /// Run a flusher around `body`.
    private func flushing(_ body: () async throws -> Void) async throws {
        let flusher = ProgressFlusher(
            servers: servers,
            playback: playback,
            network: network,
            sleep: { [waits] in try await waits.wait($0) }
        )
        let running = Task { await flusher.run() }
        defer { running.cancel() }
        try await body()
    }

    private func signIn(at url: String) async throws -> ServerSummary {
        let server = try await servers.addServer(baseURL: url, displayName: nil)
        _ = try await servers.completeLogin(serverId: server.id, sessionCookie: "beam_session=a")
        return server
    }

    @Test("launching signed in drains, and signing in to another server drains again")
    func signedInServersAreTriggers() async throws {
        _ = try await signIn(at: "https://home.invalid")
        try await flushing {
            await eventually { playback.drainCount() == 1 }

            let cabin = try await servers.addServer(
                baseURL: "https://cabin.invalid", displayName: nil)
            try await servers.selectServer(id: cabin.id)
            await settle()
            #expect(playback.drainCount() == 1, "no server's session changed")

            _ = try await servers.completeLogin(serverId: cabin.id, sessionCookie: "beam_session=b")
            await eventually { playback.drainCount() == 2 }
        }
    }

    @Test("nothing is drained while no server is signed in")
    func signedOutDrainsNothing() async throws {
        _ = try await servers.addServer(baseURL: "https://home.invalid", displayName: nil)
        try await flushing {
            await settle()
            #expect(playback.drainCount() == 0)
        }
    }

    @Test("a network that comes back drains, and one that was there all along does not")
    func reconnectingIsATrigger() async throws {
        _ = try await signIn(at: "https://home.invalid")
        try await flushing {
            network.set(true)
            await eventually { playback.drainCount() == 1 }
            await settle()
            #expect(playback.drainCount() == 1)

            network.set(false)
            network.set(true)
            await eventually { playback.drainCount() == 2 }
        }
    }

    @Test("the next drain waits as long as the core names, and stops when it names none")
    func retriesOnTheCoresSchedule() async throws {
        playback.queueDrains([.success(Fixtures.drain(retryInSecs: 90))])
        _ = try await signIn(at: "https://home.invalid")
        try await flushing {
            await eventually { waits.asked() == [.seconds(90)] }
            #expect(playback.drainCount() == 1)

            waits.finish()
            await eventually { playback.drainCount() == 2 }
            await settle()
            #expect(waits.asked() == [.seconds(90)], "an empty queue asks for no wait")
        }
    }

    @Test("a drain that throws is retried on the core's schedule, one step later each time")
    func failedDrainsBackOff() async throws {
        let locked = BeamFailure(message: "The queue is locked")
        playback.queueDrains([.failure(locked), .failure(locked), .failure(locked)])
        _ = try await signIn(at: "https://home.invalid")
        let steps = [1, 2].map { Duration.seconds(progressRetryDelaySecs(attempt: $0)) }
        try await flushing {
            await eventually { waits.asked() == [steps[0]] }
            waits.finish()
            await eventually { waits.asked() == steps }

            // A reconnect drains at once, and starts the count over.
            network.set(false)
            network.set(true)
            await eventually { waits.asked() == steps + [steps[0]] }
            #expect(playback.drainCount() == 3)
        }
    }
}

/// A network the test connects and disconnects.
private final class SwitchedNetwork: NetworkAvailability, Sendable {
    private let stream = AsyncStream.makeStream(of: Bool.self)

    func set(_ isAvailable: Bool) { stream.continuation.yield(isAvailable) }
    func updates() -> AsyncStream<Bool> { stream.stream }
}

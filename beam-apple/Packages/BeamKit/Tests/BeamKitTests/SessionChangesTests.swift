import BeamFFI
import Testing

@testable import BeamCore

/// How the core's one observer reaches everything that follows the server list.
@Suite("Session changes")
struct SessionChangesTests {
    private func server(_ id: String) -> ServerSummary {
        ServerSummary(
            id: id,
            displayName: id,
            baseUrl: "https://\(id).invalid",
            state: .loggedOut,
            isActive: false
        )
    }

    /// The first `count` lists of `updates`, by server id.
    private func first(
        _ count: Int,
        of updates: AsyncStream<[ServerSummary]>
    ) async -> [[String]] {
        var seen: [[String]] = []
        for await servers in updates {
            seen.append(servers.map(\.id))
            if seen.count == count { break }
        }
        return seen
    }

    @Test("every follower gets the list as it stands, then each announcement in order")
    func followersSeeEveryChange() async {
        let changes = SessionChanges()
        let early = changes.updates { [server("home")] }
        changes.onSessionsChanged(servers: [server("home"), server("cabin")])
        let late = changes.updates { [server("home"), server("cabin")] }
        changes.onSessionsChanged(servers: [])

        #expect(await first(3, of: early) == [["home"], ["home", "cabin"], []])
        #expect(await first(2, of: late) == [["home", "cabin"], []])
    }

    @Test("a change announced while the list is being read is not lost behind it")
    func aChangeDuringTheReadWins() async {
        let changes = SessionChanges()

        let updates = changes.updates {
            changes.onSessionsChanged(servers: [server("home"), server("cabin")])
            return [server("home")]
        }

        #expect(await first(1, of: updates) == [["home", "cabin"]])
    }

    @Test("the stored registry is read once, and again only if that failed")
    func registryIsReadOnce() async throws {
        let registry = StoredRegistry()
        let reads = Reads()

        await #expect(throws: BeamFailure.self) {
            try await registry.restore { throw BeamFailure(message: "The keychain is locked") }
        }
        try await registry.restore { await reads.add() }
        try await registry.restore { await reads.add() }

        #expect(await reads.count == 1)
    }

    private actor Reads {
        private(set) var count = 0
        func add() { count += 1 }
    }
}

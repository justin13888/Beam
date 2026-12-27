import BeamFFI
import BeamModel
import BeamTesting
import Testing

@testable import BeamSettings

/// Removing the server in use from the settings screen.
@MainActor
@Suite("Settings model")
struct SettingsModelTests {
    private let servers = FakeServerRepository()

    /// A model showing a server whose certificate the viewer accepted.
    private func loaded() async throws -> SettingsModel {
        let server = try await servers.addServer(baseURL: "beam.example.com", displayName: nil)
        try await servers.trustCertificate(serverId: server.id, fingerprint: "AA:BB")
        let model = SettingsModel(
            preferences: .default,
            servers: servers,
            sessions: FakeSessionRepository(),
            removeServer: { [servers] in try await servers.removeServer(id: $0.id) },
            onPreferencesChanged: { _ in }
        )
        await model.load()
        return model
    }

    @Test("removing the server leaves nothing of it to show")
    func removedServerIsGone() async throws {
        let model = try await loaded()
        #expect(model.trustedFingerprints == ["AA:BB"])

        await model.removeActiveServer()

        #expect(try servers.listServers().isEmpty)
        #expect(model.activeServer == nil)
        #expect(model.trustedFingerprints.isEmpty)
    }

    @Test("a server that could not be removed says why, and can be tried again")
    func unremovedServerCanBeRetried() async throws {
        let model = try await loaded()
        servers.failRemoving(with: BeamFailure(message: "The keychain is locked"))

        await model.removeActiveServer()
        #expect(model.activeServer != nil)
        #expect(model.actionMessage == "The keychain is locked")

        servers.failRemoving(with: nil)
        await model.removeActiveServer()
        #expect(model.activeServer == nil)
        #expect(try servers.listServers().isEmpty)
    }
}

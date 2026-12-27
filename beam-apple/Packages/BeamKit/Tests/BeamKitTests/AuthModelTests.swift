import AuthenticationServices
import BeamFFI
import BeamTesting
import Foundation
import Testing

@testable import BeamAuth

/// Which browser signs a viewer in, and how the system's one ends (ADR-0024).
@MainActor
@Suite("Auth model")
struct AuthModelTests {
    private let servers = FakeServerRepository()
    private let browserURL = URL(string: FakeServerRepository.browserURL)!
    private let browserLink = URL(string: FakeServerRepository.browserLink)!

    private static let certificate = CertificateDetails(
        sha256Fingerprint: "AA:BB",
        spkiSha256Base64: "",
        subject: "CN=beam.example.com",
        issuer: "CN=beam.example.com",
        notBeforeUnix: 0,
        notAfterUnix: 4_000_000_000,
        subjectAltNames: ["beam.example.com"],
        serialHex: "01",
        isSelfSigned: true,
        isExpired: false
    )

    private func makeModel() -> AuthModel {
        AuthModel(
            servers: servers,
            removeServer: { [servers] in try await servers.removeServer(id: $0.id) }
        )
    }

    /// A model that has been told to connect to a server typed without a scheme.
    private func connected(signsInThroughBrowser: Bool = true) async -> AuthModel {
        servers.setSignsInThroughBrowser(signsInThroughBrowser)
        let model = makeModel()
        model.address = "beam.example.com"
        await model.connect()
        return model
    }

    private func isInWebView(_ model: AuthModel, trusting fingerprints: [String]) -> Bool {
        guard case .signingIn(_, _, let trusted) = model.phase else { return false }
        return trusted == fingerprints
    }

    private func failure(of model: AuthModel) -> String? {
        guard case .failed(let message) = model.phase else { return nil }
        return message
    }

    // MARK: - Which browser

    @Test("the system browser is used where the server allows it")
    func systemBrowserIsPreferred() async {
        let model = await connected()

        #expect(model.phase == .inSystemBrowser(url: browserURL))
    }

    @Test("the web view is kept for a server that is too old")
    func olderServerKeepsTheWebView() async {
        let model = await connected(signsInThroughBrowser: false)

        #expect(isInWebView(model, trusting: []))
    }

    @Test("accepting a certificate pins it, and signs in through the web view")
    func pinnedServerKeepsTheWebView() async throws {
        // The system browser knows nothing of the pin and would refuse it.
        servers.present(Self.certificate)
        let model = await connected()
        #expect(model.pendingTrust?.details == Self.certificate)

        await model.acceptPendingCertificate()

        #expect(model.pendingTrust == nil)
        #expect(isInWebView(model, trusting: ["AA:BB"]))
    }

    @Test("a certificate that could not be stored stops with the reason")
    func unstoredCertificateIsReported() async {
        servers.present(Self.certificate)
        servers.failTrusting(with: BeamFailure(message: "The keychain is locked"))
        let model = await connected()

        await model.acceptPendingCertificate()

        // Going on regardless would only ask about the same certificate again.
        #expect(failure(of: model) == "The keychain is locked")
        #expect(model.pendingTrust == nil)
    }

    @Test("a pinned server that changed its certificate asks again")
    func changedCertificateAsksAgain() async throws {
        let server = try await servers.addServer(baseURL: "beam.example.com", displayName: nil)
        try await servers.trustCertificate(serverId: server.id, fingerprint: "CC:DD")
        servers.present(Self.certificate)

        let model = await connected()

        #expect(model.pendingTrust?.details == Self.certificate)
    }

    // MARK: - Coming back

    @Test("the link it comes back with signs in")
    func linkSignsIn() async throws {
        let model = await connected()

        await model.signInInSystemBrowser(at: browserURL) { url in
            #expect(url == browserURL)
            return browserLink
        }

        #expect(model.phase == .signedIn)
        let server = try #require(model.servers.first)
        guard case .authenticated = server.state else {
            Issue.record("the server is \(server.state)")
            return
        }
    }

    @Test("closing the browser says so, and the server can be chosen again")
    func cancelledSignInCanBeRetried() async throws {
        let model = await connected()

        await model.signInInSystemBrowser(at: browserURL) { _ in
            throw ASWebAuthenticationSessionError(.canceledLogin)
        }

        #expect(failure(of: model)?.contains("cancelled") == true)
        await model.signIn(to: try #require(model.servers.first))
        #expect(model.phase == .inSystemBrowser(url: browserURL))
    }

    @Test("a browser that will not open is not called a cancellation")
    func unopenedBrowserIsReported() async {
        let model = await connected()

        await model.signInInSystemBrowser(at: browserURL) { _ in
            throw ASWebAuthenticationSessionError(.presentationContextInvalid)
        }

        #expect(failure(of: model)?.contains("could not open") == true)
    }

    @Test(
        "a link that signs nobody in leaves a message",
        arguments: [
            "net.justinchung.beam://sign-in?code=forged",
            "net.justinchung.beam://sign-in",
        ])
    func refusedLinkIsReported(link: String) async throws {
        let model = await connected()
        let refused = try #require(URL(string: link))

        await model.signInInSystemBrowser(at: browserURL) { _ in refused }

        #expect(failure(of: model) != nil)
        guard case .loggedOut = model.servers.first?.state else {
            Issue.record("a refused link signed somebody in")
            return
        }
    }

    @Test("a browser that answers after the viewer gave up is ignored")
    func abandonedSignInIsIgnored() async throws {
        let model = await connected()

        await model.signInInSystemBrowser(at: browserURL) { _ in
            model.cancelSignIn()
            return browserLink
        }

        #expect(model.phase == .idle)
        guard case .loggedOut = try servers.listServers().first?.state else {
            Issue.record("an abandoned sign-in was finished")
            return
        }
    }

    // MARK: - With a code

    /// A model showing a code, and the task that waits for its approval.
    private func showingCode(
        _ prompt: DeviceLoginPrompt = Fixtures.devicePrompt()
    ) async -> (model: AuthModel, waiting: Task<Void, Never>) {
        servers.setDeviceLogin(prompt)
        let model = makeModel()
        model.address = "beam.example.com"
        let waiting = Task { await model.connectWithCode() }
        await eventually { servers.isAwaitingDeviceLogin(serverId: Self.serverId) }
        return (model, waiting)
    }

    private static let serverId = "server-1"

    private var isSignedInAtServer: Bool {
        if case .authenticated = try? servers.listServers().first?.state { return true }
        return false
    }

    @Test("a code is shown until it is approved, which signs in")
    func approvedCodeSignsIn() async {
        let (model, waiting) = await showingCode()
        #expect(model.phase == .awaitingApproval(Fixtures.devicePrompt()))

        servers.decideDeviceLogin(serverId: Self.serverId)
        await waiting.value

        #expect(model.phase == .signedIn)
        #expect(isSignedInAtServer)
    }

    @Test("a code can replace the browser being waited for")
    func codeReplacesTheBrowser() async {
        servers.setDeviceLogin(Fixtures.devicePrompt())
        let model = await connected()

        let waiting = Task { await model.signInWithCode() }
        await eventually { model.phase == .awaitingApproval(Fixtures.devicePrompt()) }
        // The browser goes away, which is not the viewer cancelling.
        await model.signInInSystemBrowser(at: browserURL) { _ in
            throw ASWebAuthenticationSessionError(.canceledLogin)
        }

        #expect(model.phase == .awaitingApproval(Fixtures.devicePrompt()))
        await eventually { servers.isAwaitingDeviceLogin(serverId: Self.serverId) }
        servers.decideDeviceLogin(serverId: Self.serverId)
        await waiting.value
    }

    @Test(
        "a code that cannot be approved says why",
        arguments: [
            (BeamFailure(message: "The server had a problem (410)", status: 410), "expired"),
            (BeamFailure(message: "The request was refused", isForbidden: true), "refused"),
        ])
    func undecidedCodeIsExplained(failure: BeamFailure, reason: String) async {
        let (model, waiting) = await showingCode()

        servers.decideDeviceLogin(serverId: Self.serverId, failure: failure)
        await waiting.value

        #expect(self.failure(of: model)?.contains(reason) == true)
    }

    @Test("a server without the device grant sends the viewer to a browser")
    func unofferedCodeIsExplained() async {
        servers.setDeviceLogin(
            nil,
            failure: BeamFailure(message: "The server had a problem (501)", status: 501)
        )
        let model = makeModel()
        model.address = "beam.example.com"

        await model.connectWithCode()

        #expect(failure(of: model)?.contains("Use your browser") == true)
    }

    @Test("accepting a certificate goes on with the code that was asked for")
    func pinnedServerStillShowsACode() async {
        servers.present(Self.certificate)
        servers.setDeviceLogin(Fixtures.devicePrompt())
        let model = makeModel()
        model.address = "beam.example.com"
        await model.connectWithCode()
        #expect(model.pendingTrust?.details == Self.certificate)

        let waiting = Task { await model.acceptPendingCertificate() }
        await eventually { servers.isAwaitingDeviceLogin(serverId: Self.serverId) }

        #expect(model.phase == .awaitingApproval(Fixtures.devicePrompt()))
        servers.decideDeviceLogin(serverId: Self.serverId)
        await waiting.value
    }

    @Test("a code approved after the viewer gave up leaves nobody signed in")
    func abandonedCodeIsSignedOut() async {
        let (model, waiting) = await showingCode()

        model.cancelSignIn()
        servers.decideDeviceLogin(serverId: Self.serverId)
        await waiting.value

        #expect(model.phase == .idle)
        #expect(!isSignedInAtServer)
    }

    @Test(
        "a code approved late ends its own sign-in, unless the viewer signed in there meanwhile",
        arguments: [("server-1", true), ("server-2", false)])
    func lateCodeAfterAnotherSignIn(
        signedInTo chosen: String, keepsTheCodesServer: Bool
    ) async throws {
        let (model, waiting) = await showingCode()
        model.cancelSignIn()
        _ = try await servers.addServer(baseURL: "other.example.com", displayName: nil)
        await model.completeSignIn(serverId: chosen, cookie: "opaque")

        servers.decideDeviceLogin(serverId: Self.serverId)
        await waiting.value

        #expect(model.phase == .signedIn)
        #expect(isSignedInAtServer == keepsTheCodesServer)
        guard case .authenticated = try servers.sessionState(serverId: chosen) else {
            Issue.record("the server the viewer signed in to was signed out")
            return
        }
    }

    // MARK: - Removing a server

    @Test("a pinned server that was removed signs in through the system browser")
    func removedServerStartsAfresh() async throws {
        servers.present(Self.certificate)
        let model = await connected()
        await model.acceptPendingCertificate()
        model.cancelSignIn()

        await model.remove(try #require(model.servers.first))
        #expect(model.servers.isEmpty)

        // The server has since been given a certificate the device trusts.
        servers.present(nil)
        await model.connect()
        #expect(model.phase == .inSystemBrowser(url: browserURL))
    }

    @Test("a server that could not be removed stays listed, with the reason")
    func unremovedServerIsReported() async throws {
        servers.failRemoving(with: BeamFailure(message: "The keychain is locked"))
        let model = await connected()
        model.cancelSignIn()
        let server = try #require(model.servers.first)

        await model.remove(server)

        #expect(failure(of: model) == "The keychain is locked")
        #expect(model.servers.map(\.id) == [server.id])
    }
}

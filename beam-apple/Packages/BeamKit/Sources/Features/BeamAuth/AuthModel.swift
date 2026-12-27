import AuthenticationServices
import BeamCore
import BeamFFI
import BeamModel
import Foundation

/// Connecting to a server and signing in.
///
/// Sign-in opens the system browser, where passkeys work, and the browser comes
/// back with a link holding a code only the core can exchange (ADR-0024).
///
/// A web view whose cookie jar is read is kept for two kinds of server: one too
/// old to hand out such a code, and one the viewer trusted by its certificate's
/// fingerprint. Only this app knows of that fingerprint, so the system browser
/// would refuse the server.
///
/// Either way the viewer can ask for a code instead and approve it on another
/// device (ADR-0017). That needs no browser here, and the core does all of its
/// network traffic, so a certificate the viewer accepted is no obstacle.
@MainActor
@Observable
public final class AuthModel {
    /// What the sign-in screen is doing.
    public enum Phase: Equatable {
        /// Waiting for a server address.
        case idle
        /// Reaching the server.
        case connecting
        /// Waiting for the system browser to come back from this URL.
        case inSystemBrowser(url: URL)
        /// Showing the web view at this URL, which accepts these certificates.
        case signingIn(url: URL, serverId: String, trustedFingerprints: [String])
        /// Showing a code to approve in any browser.
        case awaitingApproval(DeviceLoginPrompt)
        /// Signed in.
        case signedIn
        /// Stopped, with a reason.
        case failed(String)
    }

    /// Where the flow has got to.
    public private(set) var phase: Phase = .idle
    /// Servers already set up on this device.
    public private(set) var servers: [ServerSummary] = []
    /// A certificate awaiting a decision, with the host that presented it.
    public private(set) var pendingTrust: (host: String, details: CertificateDetails)?

    /// The address being typed.
    public var address = ""

    @ObservationIgnored private let registry: any ServerRepository
    @ObservationIgnored private let removeServer: @MainActor (ServerSummary) async throws -> Void
    /// The server being signed in to, which is the one a certificate is for.
    @ObservationIgnored private var pendingServerId: String?
    /// How, which outlives a certificate decision on the way.
    @ObservationIgnored private var pendingMethod: Method = .browser
    /// The server `Phase.signedIn` is about.
    @ObservationIgnored private var signedInServerId: String?

    private enum Method {
        case browser
        case code
    }

    /// Build a model over the server seam.
    ///
    /// - Parameter removeServer: forgets a server and everything this device
    ///   keeps for it, its downloads among them.
    public init(
        servers: any ServerRepository,
        removeServer: @escaping @MainActor (ServerSummary) async throws -> Void
    ) {
        self.registry = servers
        self.removeServer = removeServer
    }

    /// Whether a server is being reached, so another must not be chosen yet.
    public var isConnecting: Bool { phase == .connecting }

    /// Load the registry.
    public func load() async {
        servers = (try? await registry.restore()) ?? []
    }

    /// Add the typed address and begin signing in.
    public func connect() async {
        await connect(by: .browser)
    }

    /// Add the typed address and sign in with a code instead of a browser here.
    public func connectWithCode() async {
        await connect(by: .code)
    }

    /// Sign in to a server already in the registry.
    public func signIn(to server: ServerSummary) async {
        await beginSignIn(serverId: server.id, by: .browser)
    }

    /// Sign in to a server already in the registry with a code.
    public func signInWithCode(to server: ServerSummary) async {
        await beginSignIn(serverId: server.id, by: .code)
    }

    /// Give up on the browser being waited for, and ask for a code instead.
    public func signInWithCode() async {
        guard let pendingServerId else { return }
        await beginSignIn(serverId: pendingServerId, by: .code)
    }

    /// Forget a server, and everything this device keeps for it.
    public func remove(_ server: ServerSummary) async {
        do {
            try await removeServer(server)
            phase = .idle
        } catch {
            handle(error)
        }
        // What is still stored, so a server that could not be erased is listed
        // and can be tried again.
        await load()
    }

    /// Accept the certificate currently awaiting a decision, and retry.
    ///
    /// The digest shown is the whole-certificate SHA-256, the value
    /// `openssl x509 -fingerprint -sha256` prints -- a trust decision the user
    /// cannot independently verify is theatre.
    public func acceptPendingCertificate() async {
        guard let pending = pendingTrust, let serverId = pendingServerId else { return }
        pendingTrust = nil
        phase = .connecting
        do {
            try await registry.trustCertificate(
                serverId: serverId,
                fingerprint: pending.details.sha256Fingerprint
            )
        } catch {
            handle(error)
            return
        }
        await beginSignIn(serverId: serverId, by: pendingMethod)
    }

    /// Dismiss the trust prompt without accepting.
    public func rejectPendingCertificate() {
        pendingTrust = nil
        phase = .failed("The certificate was not trusted, so Beam did not connect.")
    }

    /// Sign in at `url`, the one `Phase.inSystemBrowser` holds.
    ///
    /// - Parameter open: opens the system browser and answers the link it comes
    ///   back with.
    public func signInInSystemBrowser(
        at url: URL,
        opening open: @MainActor (URL) async throws -> URL
    ) async {
        let link: URL
        do {
            link = try await open(url)
        } catch {
            guard phase == .inSystemBrowser(url: url) else { return }
            phase = .failed(Self.message(forBrowserFailure: error))
            return
        }
        // Given up on, or replaced by another, while the browser was in front.
        guard phase == .inSystemBrowser(url: url) else { return }
        phase = .connecting
        do {
            guard let signIn = try await registry.completeBrowserLogin(link: link.absoluteString)
            else {
                phase = .failed("The browser came back without signing you in. Try again.")
                return
            }
            finishSignIn(to: signIn.serverId)
        } catch {
            handle(error)
        }
    }

    /// Hand a cookie lifted from the web view to the core.
    public func completeSignIn(serverId: String, cookie: String) async {
        do {
            _ = try await registry.completeLogin(serverId: serverId, sessionCookie: cookie)
            finishSignIn(to: serverId)
        } catch {
            phase = .failed(BeamFailure.from(error).message)
        }
    }

    /// Abandon a sign-in in progress.
    public func cancelSignIn() {
        phase = .idle
    }

    private func connect(by method: Method) async {
        let address = address.trimmingCharacters(in: .whitespaces)
        guard !address.isEmpty else { return }
        phase = .connecting
        do {
            let summary = try await registry.addServer(baseURL: address, displayName: nil)
            try await registry.selectServer(id: summary.id)
            servers = (try? registry.listServers()) ?? servers
            await beginSignIn(serverId: summary.id, by: method)
        } catch {
            handle(error)
        }
    }

    private func beginSignIn(serverId: String, by method: Method) async {
        phase = .connecting
        pendingServerId = serverId
        pendingMethod = method
        switch method {
        case .browser: await beginInBrowser(serverId: serverId)
        case .code: await signInByCode(serverId: serverId)
        }
    }

    /// Show a code, and wait for the core to see it approved.
    private func signInByCode(serverId: String) async {
        let prompt: DeviceLoginPrompt
        do {
            try await registry.selectServer(id: serverId)
            prompt = try await registry.startDeviceLogin(serverId: serverId)
        } catch {
            handle(error, inSignInByCode: true)
            return
        }
        phase = .awaitingApproval(prompt)
        do {
            _ = try await registry.awaitDeviceLogin(serverId: serverId, prompt: prompt)
        } catch {
            if phase == .awaitingApproval(prompt) { handle(error, inSignInByCode: true) }
            return
        }
        switch phase {
        case .awaitingApproval(prompt):
            finishSignIn(to: serverId)
        case .signedIn where signedInServerId == serverId:
            break
        default:
            // Approved after the viewer gave up here, or signed in to another
            // server instead. The core's wait cannot be called off, so what it
            // signed in to is ended instead.
            try? await registry.logout(serverId: serverId)
        }
    }

    private func finishSignIn(to serverId: String) {
        servers = (try? registry.listServers()) ?? servers
        signedInServerId = serverId
        phase = .signedIn
    }

    private func beginInBrowser(serverId: String) async {
        do {
            try await registry.selectServer(id: serverId)
            let fingerprints = try registry.trustedCertificates(serverId: serverId)
            if fingerprints.isEmpty {
                if let address = try await registry.startBrowserLogin(serverId: serverId) {
                    show(address) { .inSystemBrowser(url: $0) }
                    return
                }
            } else {
                try await registry.probe(serverId: serverId)
            }
            show(try registry.loginURL(serverId: serverId)) {
                .signingIn(url: $0, serverId: serverId, trustedFingerprints: fingerprints)
            }
        } catch {
            handle(error)
        }
    }

    private func show(_ address: String, as phaseAt: (URL) -> Phase) {
        guard let url = URL(string: address) else {
            phase = .failed("The server returned an unusable sign-in address.")
            return
        }
        phase = phaseAt(url)
    }

    private static func message(forBrowserFailure error: Error) -> String {
        if let error = error as? ASWebAuthenticationSessionError, error.code == .canceledLogin {
            return "Sign-in was cancelled. Choose your server to try again."
        }
        return "Beam could not open the browser. Try again."
    }

    private func handle(_ error: Error, inSignInByCode: Bool = false) {
        let failure = BeamFailure.from(error)
        if let certificate = failure.untrustedCertificate, let host = failure.untrustedHost {
            pendingTrust = (host, certificate)
            phase = .idle
            return
        }
        phase = .failed(
            (inSignInByCode ? Self.message(forCodeFailure: failure) : nil) ?? failure.message
        )
    }

    /// What two answers mean to a sign-in with a code and to nothing else.
    private static func message(forCodeFailure failure: BeamFailure) -> String? {
        switch failure.status {
        case 410: "The code expired before it was approved. Ask for a new one."
        case 501: "This server does not offer sign-in with a code. Use your browser instead."
        default: nil
        }
    }
}

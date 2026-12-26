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
        let trimmed = address.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty else { return }
        await connect(to: trimmed)
    }

    /// Sign in to a server already in the registry.
    public func signIn(to server: ServerSummary) async {
        await beginSignIn(serverId: server.id)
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
        await beginSignIn(serverId: serverId)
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
            guard try await registry.completeBrowserLogin(link: link.absoluteString) != nil else {
                phase = .failed("The browser came back without signing you in. Try again.")
                return
            }
            servers = (try? registry.listServers()) ?? servers
            phase = .signedIn
        } catch {
            handle(error)
        }
    }

    /// Hand a cookie lifted from the web view to the core.
    public func completeSignIn(serverId: String, cookie: String) async {
        do {
            _ = try await registry.completeLogin(serverId: serverId, sessionCookie: cookie)
            servers = (try? registry.listServers()) ?? servers
            phase = .signedIn
        } catch {
            phase = .failed(BeamFailure.from(error).message)
        }
    }

    /// Abandon a sign-in in progress.
    public func cancelSignIn() {
        phase = .idle
    }

    private func connect(to address: String) async {
        phase = .connecting
        do {
            let summary = try await registry.addServer(baseURL: address, displayName: nil)
            try await registry.selectServer(id: summary.id)
            servers = (try? registry.listServers()) ?? servers
            await beginSignIn(serverId: summary.id)
        } catch {
            handle(error)
        }
    }

    private func beginSignIn(serverId: String) async {
        phase = .connecting
        pendingServerId = serverId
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

    private func handle(_ error: Error) {
        let failure = BeamFailure.from(error)
        if let certificate = failure.untrustedCertificate, let host = failure.untrustedHost {
            pendingTrust = (host, certificate)
            phase = .idle
            return
        }
        phase = .failed(failure.message)
    }
}

import BeamFFI
import Security
import SwiftUI
import WebKit

/// The in-app browser some sign-ins run in, and the cookie lift.
///
/// Used only where the system browser cannot be: see ``AuthModel``. Passkeys do
/// not work here, and the app has to read the session out of the cookie jar.
///
/// The cookie is read from `WKHTTPCookieStore` after every navigation rather
/// than by matching a redirect URL, because the server chooses where to send
/// the browser after the exchange and matching that would couple this screen
/// to a redirect path the server is free to change.
struct SignInWebView {
    /// Where to start.
    let url: URL
    /// The origin whose cookie is wanted, so another host's cookie is never
    /// lifted from a redirect through an identity provider.
    let host: String
    /// The certificates the viewer accepted for that host, by fingerprint.
    let trustedFingerprints: [String]
    /// Called once, with the session cookie's value. The value alone: the
    /// core presents it under the name every server reads.
    let onCookie: (String) -> Void

    /// The names `beam-server` may set its session cookie under, preferred
    /// first: `__Host-beam_session` over HTTPS, and `beam_session` on a
    /// server serving plain HTTP (ADR-0023).
    static let cookieNames = ["__Host-beam_session", "beam_session"]
}

#if os(iOS)
extension SignInWebView: UIViewRepresentable {
    func makeUIView(context: Context) -> WKWebView {
        context.coordinator.makeWebView(url: url)
    }

    func updateUIView(_ webView: WKWebView, context: Context) {}

    func makeCoordinator() -> SignInCoordinator {
        SignInCoordinator(
            host: host,
            trustedFingerprints: trustedFingerprints,
            onCookie: onCookie
        )
    }
}
#else
extension SignInWebView: NSViewRepresentable {
    func makeNSView(context: Context) -> WKWebView {
        context.coordinator.makeWebView(url: url)
    }

    func updateNSView(_ webView: WKWebView, context: Context) {}

    func makeCoordinator() -> SignInCoordinator {
        SignInCoordinator(
            host: host,
            trustedFingerprints: trustedFingerprints,
            onCookie: onCookie
        )
    }
}
#endif

/// Drives the web view and watches its cookie store.
final class SignInCoordinator: NSObject, WKNavigationDelegate {
    private let host: String
    private let trustedFingerprints: [String]
    private let onCookie: (String) -> Void
    private var delivered = false

    init(
        host: String,
        trustedFingerprints: [String] = [],
        onCookie: @escaping (String) -> Void
    ) {
        self.host = host
        self.trustedFingerprints = trustedFingerprints
        self.onCookie = onCookie
    }

    func makeWebView(url: URL) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        // A non-persistent store, so the sign-in leaves nothing behind on the
        // device and a second sign-in starts clean rather than silently
        // reusing a session the user thought they had ended.
        configuration.websiteDataStore = .nonPersistent()

        let webView = WKWebView(frame: .zero, configuration: configuration)
        webView.navigationDelegate = self
        webView.load(URLRequest(url: url))
        return webView
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        checkForCookie(in: webView)
    }

    func webView(
        _ webView: WKWebView,
        didFailProvisionalNavigation navigation: WKNavigation!,
        withError error: Error
    ) {
        // A provisional failure is routine here -- the identity provider
        // redirects through hosts that may refuse the app's user agent -- and
        // the cookie may already have been set before it happened.
        checkForCookie(in: webView)
    }

    func webView(
        _ webView: WKWebView,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler:
            @escaping @MainActor @Sendable (
                URLSession.AuthChallengeDisposition, URLCredential?
            ) -> Void
    ) {
        let space = challenge.protectionSpace
        guard space.authenticationMethod == NSURLAuthenticationMethodServerTrust,
            let trust = space.serverTrust,
            let chain = SecTrustCopyCertificateChain(trust) as? [SecCertificate],
            let leaf = chain.first,
            admits(certificate: SecCertificateCopyData(leaf) as Data, from: space.host)
        else {
            completionHandler(.performDefaultHandling, nil)
            return
        }
        completionHandler(.useCredential, URLCredential(trust: trust))
    }

    /// Whether the viewer accepted `certificate`, in DER, for the server being
    /// signed in to. Anything else is the platform's to judge.
    func admits(certificate: Data, from presenter: String, at now: Date = .now) -> Bool {
        presenter.lowercased() == host.lowercased()
            && pinnedCertificateAccepted(
                der: certificate,
                host: presenter,
                trustedFingerprints: trustedFingerprints,
                nowUnix: Int64(now.timeIntervalSince1970)
            )
    }

    private func checkForCookie(in webView: WKWebView) {
        guard !delivered else { return }
        webView.configuration.websiteDataStore.httpCookieStore.getAllCookies {
            [weak self] cookies in
            guard let self, !self.delivered else { return }
            let pairs =
                cookies
                .filter { self.matchesHost($0.domain) }
                .map { (name: $0.name, value: $0.value) }
            guard let value = Self.sessionValue(in: pairs) else { return }
            self.delivered = true
            self.onCookie(value)
        }
    }

    /// The session cookie's value among `cookies`, under the first of
    /// `SignInWebView.cookieNames` that holds one.
    static func sessionValue(in cookies: [(name: String, value: String)]) -> String? {
        for name in SignInWebView.cookieNames {
            if let cookie = cookies.first(where: { $0.name == name && !$0.value.isEmpty }) {
                return cookie.value
            }
        }
        return nil
    }

    /// Whether a cookie's domain covers the server we are signing in to.
    ///
    /// Without this, a cookie called `beam_session` set by some other host in
    /// the redirect chain would be lifted and handed to the core as if it were
    /// the server's.
    func matchesHost(_ domain: String) -> Bool {
        let normalized = domain.hasPrefix(".") ? String(domain.dropFirst()) : domain
        return host == normalized || host.hasSuffix(".\(normalized)")
    }
}

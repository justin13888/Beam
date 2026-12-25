package dev.beam.android.feature.auth

import android.annotation.SuppressLint
import android.content.Context
import android.net.http.SslCertificate
import android.net.http.SslError
import android.os.Build
import android.webkit.ClientCertRequest
import android.webkit.CookieManager
import android.webkit.SslErrorHandler
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.net.toUri
import uniffi.beam_client_core.pinnedCertificateAccepted
import uniffi.beam_client_core.sessionCookieNames

/**
 * The names `beam-server` may set its session cookie under, preferred first,
 * as the core that sends it lists them: `__Host-beam_session` over HTTPS, and
 * `beam_session` on a server serving plain HTTP (ADR-0023).
 */
internal val SESSION_COOKIES: List<String> by lazy { sessionCookieNames() }

/**
 * The OIDC sign-in flow, hosted in an in-app browser.
 *
 * A [WebView] rather than a Custom Tab, and the reason is the cookie. The
 * server's only credential is an httpOnly session cookie, and
 * `sanitize_redirect_path` accepts only same-origin relative paths, so the
 * provider cannot redirect to a custom scheme the app could intercept. A
 * Custom Tab's cookie jar is not readable by the app, so the credential would
 * be set somewhere the app can never see it. A WebView's jar is readable
 * through [CookieManager], which makes this the only flow the server supports
 * as it stands.
 *
 * This is an interim. A native token mint would be better on every axis, and
 * the [dev.beam.android.core.ffi] seam is shaped so it can replace this
 * without the screens changing.
 *
 * [trustedFingerprints] are the certificates the viewer accepted for the
 * server [url] is on; see [SignInWebViewClient] for what they admit.
 *
 * [onEnd] is called when the browser leaves the screen, however the sign-in
 * went, before the view is destroyed.
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable
internal fun SignInWebView(
    url: String,
    trustedFingerprints: List<String>,
    onSessionCookie: (String) -> Unit,
    modifier: Modifier = Modifier,
    clientCertificate: String? = null,
    onClientCertificateRequest: (ClientCertRequest) -> Unit = ClientCertRequest::ignore,
    onStart: (url: String, clientCertificate: String?) -> Unit = { _, _ -> },
    onEnd: () -> Unit = {},
) {
    DisposableEffect(url) {
        onDispose {
            // Flushed on the way out so a cookie written just before the view
            // is torn down is not lost with it.
            CookieManager.getInstance().flush()
        }
    }

    val client = {
        SignInWebViewClient(
            url,
            trustedFingerprints,
            onSessionCookie,
            onClientCertificateRequest = onClientCertificateRequest,
        )
    }

    AndroidView(
        modifier = modifier,
        factory = { context ->
            SignInBrowserView(context).apply {
                // The provider's login page is an ordinary web page and will
                // not render without these; Dex's own form does not work with
                // JavaScript disabled.
                settings.javaScriptEnabled = true
                settings.domStorageEnabled = true
                CookieManager.getInstance().setAcceptThirdPartyCookies(this, true)

                webViewClient = client()
                // An earlier session's cookie is still in the jar, and would
                // be taken for this sign-in's at the first page.
                forgetSession(url)
                onStart(url, clientCertificate)
                // The WebView remembers its answers to requests for a client
                // certificate for as long as the app runs. Forgotten first, or
                // a certificate chosen since would never be shown.
                WebView.clearClientCertPreferences { open(url) }
            }
        },
        onRelease = { view ->
            onEnd()
            // A WebView runs until it is destroyed, whether or not anything
            // shows it: its renderer, its timers, and the work its library
            // does in this process when Android trims a cached app (#606).
            view.destroy()
        },
        update = { view ->
            // Set again here, so a view that outlives a change of pins decides
            // by the current ones.
            view.webViewClient = client()
        },
    )
}

/** A [WebView] that opens nothing once destroyed, for the callbacks that arrive after its screen has gone. */
private class SignInBrowserView(
    context: Context,
) : WebView(context) {
    private var isDestroyed = false

    fun open(url: String) {
        if (!isDestroyed) loadUrl(url)
    }

    override fun destroy() {
        isDestroyed = true
        super.destroy()
    }
}

/**
 * Whether a certificate the WebView refused may be accepted because the user
 * pinned it: the core's rule (`pinned_certificate_accepted`), the same one the
 * OkHttp stack's trust manager asks. A seam rather than a direct call so the
 * client can be tested on the JVM, where the core's native library is not
 * loaded.
 */
internal fun interface PinnedCertificateDecision {
    fun accepts(
        der: ByteArray,
        host: String,
        trustedFingerprints: List<String>,
        nowUnix: Long,
    ): Boolean
}

/** The core's rule, which is the only one production uses. */
internal object CorePinnedCertificateDecision : PinnedCertificateDecision {
    override fun accepts(
        der: ByteArray,
        host: String,
        trustedFingerprints: List<String>,
        nowUnix: Long,
    ): Boolean = pinnedCertificateAccepted(der, host, trustedFingerprints, nowUnix)
}

/**
 * The sign-in browser's client: watches for the session cookie, and lets a
 * certificate the user pinned through where the WebView would refuse it.
 *
 * Without the second, browser sign-in to a server with a self-signed
 * certificate fails even after the viewer accepted it, because the WebView
 * does not share the trust manager the app's own HTTP stack uses. The
 * exception is as narrow as that trust manager's: only on the host [signInUrl]
 * names -- the server the pins were recorded for, never the identity provider
 * a redirect leads to -- and only when the core's rule admits the certificate
 * for that host at this moment. Everything else is cancelled, which is what
 * the WebView does without an override.
 */
internal class SignInWebViewClient(
    private val signInUrl: String,
    private val trustedFingerprints: List<String>,
    private val onSessionCookie: (String) -> Unit,
    private val decision: PinnedCertificateDecision = CorePinnedCertificateDecision,
    private val nowUnix: () -> Long = { System.currentTimeMillis() / MILLIS_PER_SECOND },
    private val cookieFor: (String) -> String? = ::sessionCookie,
    private val onClientCertificateRequest: (ClientCertRequest) -> Unit = ClientCertRequest::ignore,
) : WebViewClient() {
    /** Never answered by the browser on its own: see [SignInCertificates]. */
    override fun onReceivedClientCertRequest(
        view: WebView?,
        request: ClientCertRequest,
    ): Unit = onClientCertificateRequest(request)

    override fun onPageFinished(
        view: WebView?,
        finishedUrl: String?,
    ) {
        super.onPageFinished(view, finishedUrl)
        // Checked on every completed navigation rather than on a single
        // expected redirect: the OIDC flow's exact hop count depends on the
        // provider and on whether the viewer already had a session, so the
        // cookie's appearance is the only reliable signal.
        //
        // Always the server's own cookie, whatever page finished: the flow ends
        // on the web app, which may be on another host than the API, and the
        // jar gives a cookie only for the host that set it.
        cookieFor(signInUrl)?.let(onSessionCookie)
    }

    // Not calling super: its default is `cancel()`, which `decide` already
    // does for everything it does not admit.
    @SuppressLint("WebViewClientOnReceivedSslError")
    override fun onReceivedSslError(
        view: WebView?,
        handler: SslErrorHandler?,
        error: SslError?,
    ) {
        decide(error, proceed = { handler?.proceed() }, cancel = { handler?.cancel() })
    }

    /**
     * [proceed] when the core admits the presented certificate for this
     * server, otherwise [cancel]. Exactly one of them is called.
     *
     * Split from [onReceivedSslError] because an `SslErrorHandler` cannot be
     * constructed outside the framework.
     */
    internal fun decide(
        error: SslError?,
        proceed: () -> Unit,
        cancel: () -> Unit,
    ) {
        if (admits(error)) proceed() else cancel()
    }

    private fun admits(error: SslError?): Boolean {
        if (error == null || trustedFingerprints.isEmpty()) return false
        val pinnedHost = hostOf(signInUrl) ?: return false
        val host = error.url?.let { hostOf(it) } ?: return false
        if (host != pinnedHost) return false
        val der = error.certificate?.der() ?: return false
        return decision.accepts(der, host, trustedFingerprints, nowUnix())
    }

    private companion object {
        const val MILLIS_PER_SECOND = 1_000L

        /**
         * Where `SslCertificate` keeps the certificate in its saved state;
         * the only way to the encoded form before API 29.
         */
        const val SAVED_CERTIFICATE_KEY = "x509-certificate"

        /**
         * A URL's host as both sides spell it: lower-cased, without a trailing
         * root dot, and an IPv6 literal without its brackets.
         */
        fun hostOf(url: String): String? =
            url
                .toUri()
                .host
                ?.removePrefix("[")
                ?.removeSuffix("]")
                ?.trimEnd('.')
                ?.lowercase()
                ?.takeIf(String::isNotEmpty)

        fun SslCertificate.der(): ByteArray? =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                x509Certificate?.encoded
            } else {
                SslCertificate.saveState(this).getByteArray(SAVED_CERTIFICATE_KEY)
            }
    }
}

/** The session cookie's value from the cookie jar for [url], if it is there yet. */
internal fun sessionCookie(url: String): String? = CookieManager.getInstance().getCookie(url)?.let(::sessionCookieIn)

/**
 * Takes the server's session cookie out of the WebView's jar, so that the next
 * one found there is one a sign-in has just set. The session itself is
 * untouched: the app keeps its own copy of the credential.
 */
private fun forgetSession(url: String) {
    val jar = CookieManager.getInstance()
    expiredSessionCookies(url, SESSION_COOKIES).forEach { jar.setCookie(url, it) }
}

/**
 * `Set-Cookie` values that delete the cookies [names] on the server [url] is
 * on. With the attributes the server sets them with, or a jar would refuse
 * them: a `__Host-` name is accepted, expired or not, only as `Secure` and
 * `Path=/`.
 */
internal fun expiredSessionCookies(
    url: String,
    names: List<String>,
): List<String> {
    val secure = if (url.toUri().scheme.equals("https", ignoreCase = true)) "; Secure" else ""
    return names.map { "$it=; Path=/; Max-Age=0$secure" }
}

/**
 * The session cookie's value in a `Cookie` header's worth of [cookies], under
 * the first of [names] that holds one. The value alone: the core presents it
 * under the name every server reads.
 */
internal fun sessionCookieIn(
    cookies: String,
    names: List<String> = SESSION_COOKIES,
): String? {
    val pairs =
        cookies
            .split(';')
            .map(String::trim)
            .filter { '=' in it }
            .associate { it.substringBefore('=') to it.substringAfter('=') }
    return names.firstNotNullOfOrNull { name -> pairs[name]?.takeIf(String::isNotEmpty) }
}

package dev.beam.android.benchmark.journeys

import android.annotation.SuppressLint
import okhttp3.FormBody
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLContext
import javax.net.ssl.X509TrustManager

/**
 * The person at the browser: approving a device sign-in at Dex over plain
 * HTTP against Dex's real forms -- `GET` the device page, `POST` its form,
 * answer the login form, follow each redirect by hand -- as the end-to-end
 * tier's `DexBrowser` does.
 *
 * Every address Dex hands out starts with its issuer, which resolves only on
 * the host, so each is moved onto [Stack.dex] before it is followed, and the
 * issuer's path is put back on a device callback Dex sent without it
 * (dexidp/dex#4571, documented in `dex/config.yaml`).
 */
internal class DexApproval(
    private val http: OkHttpClient = stackClient(),
) {
    private val issuer: HttpUrl = Stack.issuer.toHttpUrl()
    private val reach: HttpUrl = Stack.dex.toHttpUrl()
    private val issuerPath: String = issuer.encodedPath.trimEnd('/')

    /** Approve the device sign-in showing [userCode] as [Stack]'s account. */
    fun approve(userCode: String) {
        val page =
            onReach(
                issuer
                    .newBuilder()
                    .encodedPath("$issuerPath/device")
                    .addQueryParameter("user_code", userCode)
                    .build(),
            )
        val body =
            get(page).use { response ->
                check(response.code == HTTP_OK) { "Dex answered $page with ${response.code}" }
                response.body.string()
            }
        val action = checkNotNull(formAction(body)) { "Dex's device page has no form" }
        val next =
            post(page.resolve(action)!!, FormBody.Builder().add("user_code", userCode).build()).use { response ->
                location(response, page)
            }
        val finished = throughDex(next)
        check(isDeviceCallback(finished)) { "Dex finished the approval at $finished, not its device callback" }
        get(finished).use { response ->
            check(response.code == HTTP_OK) { "Dex's device callback answered ${response.code}" }
        }
    }

    /** Follow Dex from [start], answering its login form, until it leaves Dex. */
    private fun throughDex(start: HttpUrl): HttpUrl {
        var at = start
        repeat(MAX_HOPS) {
            at = onReach(at)
            if (!isDex(at) || isDeviceCallback(at)) return at
            at =
                get(at).use { response ->
                    when {
                        response.isRedirect -> {
                            location(response, at)
                        }

                        response.code == HTTP_OK -> {
                            val action =
                                checkNotNull(formAction(response.body.string())) {
                                    "Dex served $at with no form to submit"
                                }
                            val login =
                                FormBody
                                    .Builder()
                                    .add("login", Stack.ACCOUNT_EMAIL)
                                    .add("password", Stack.ACCOUNT_PASSWORD)
                                    .build()
                            post(at.resolve(action)!!, login).use { posted ->
                                check(posted.isRedirect) { "Dex refused the password (answered ${posted.code})" }
                                location(posted, at)
                            }
                        }

                        else -> {
                            error("Dex answered $at with ${response.code}")
                        }
                    }
                }
        }
        error("gave up after $MAX_HOPS redirects inside Dex")
    }

    private fun onReach(url: HttpUrl): HttpUrl {
        val moved =
            if (url.host == issuer.host && url.port == issuer.port) {
                url
                    .newBuilder()
                    .scheme(reach.scheme)
                    .host(reach.host)
                    .port(reach.port)
                    .build()
            } else {
                url
            }
        return if (isOnReach(moved) && moved.encodedPath == "/device/callback") {
            moved.newBuilder().encodedPath("$issuerPath/device/callback").build()
        } else {
            moved
        }
    }

    private fun isOnReach(url: HttpUrl): Boolean = url.host == reach.host && url.port == reach.port

    private fun isDex(url: HttpUrl): Boolean = isOnReach(url) && url.encodedPath.startsWith(issuerPath)

    private fun isDeviceCallback(url: HttpUrl): Boolean = isDex(url) && url.encodedPath == "$issuerPath/device/callback"

    private fun get(url: HttpUrl): Response = http.newCall(Request.Builder().url(url).build()).execute()

    private fun post(
        url: HttpUrl,
        form: FormBody,
    ): Response =
        http
            .newCall(
                Request
                    .Builder()
                    .url(url)
                    .post(form)
                    .build(),
            ).execute()

    private companion object {
        const val HTTP_OK = 200

        /** The most redirects one approval may take before it is a loop. */
        const val MAX_HOPS = 16
    }
}

/**
 * A client that trusts the stack's one certificate and nothing else, and
 * follows no redirect by itself.
 */
private fun stackClient(): OkHttpClient {
    val trust = StackCertificateTrust(Stack.certificateSha256)
    val tls = SSLContext.getInstance("TLS").apply { init(null, arrayOf(trust), null) }
    return OkHttpClient
        .Builder()
        .sslSocketFactory(tls.socketFactory, trust)
        .followRedirects(false)
        .followSslRedirects(false)
        .callTimeout(30, TimeUnit.SECONDS)
        .build()
}

/**
 * Accepts the certificate whose SHA-256 is [sha256Hex] and refuses every
 * other. The hostname is still verified, by OkHttp, against its SAN.
 */
@SuppressLint("CustomX509TrustManager")
private class StackCertificateTrust(
    private val sha256Hex: String,
) : X509TrustManager {
    override fun checkServerTrusted(
        chain: Array<out X509Certificate>?,
        authType: String?,
    ) {
        val leaf = chain?.firstOrNull() ?: throw CertificateException("the server presented no certificate")
        val digest =
            MessageDigest
                .getInstance("SHA-256")
                .digest(leaf.encoded)
                .joinToString("") { "%02X".format(it) }
        if (!digest.equals(sha256Hex, ignoreCase = true)) {
            throw CertificateException("not the stack's certificate: $digest")
        }
    }

    override fun checkClientTrusted(
        chain: Array<out X509Certificate>?,
        authType: String?,
    ): Unit = throw CertificateException("this client accepts no client certificates")

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}

/** Where [response] redirects to, resolved against the URL it answered. */
private fun location(
    response: Response,
    base: HttpUrl,
): HttpUrl {
    val raw = checkNotNull(response.header("Location")) { "${response.request.url} redirects with no Location" }
    return checkNotNull(base.resolve(raw)) { "an unresolvable Location: $raw" }
}

/** The `action` of the first form in [html], with its entities decoded. */
private fun formAction(html: String): String? {
    val form = html.indexOf("<form").takeIf { it >= 0 } ?: return null
    val tag = html.substring(form)
    val marker = "action=\""
    val start = tag.indexOf(marker).takeIf { it >= 0 }?.plus(marker.length) ?: return null
    val end = tag.indexOf('"', start).takeIf { it >= 0 } ?: return null
    return tag.substring(start, end).replace("&amp;", "&")
}

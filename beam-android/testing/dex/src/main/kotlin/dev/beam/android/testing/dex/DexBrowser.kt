package dev.beam.android.testing.dex

import okhttp3.FormBody
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response

/**
 * The person at the browser: approving a device sign-in at Dex over plain
 * HTTP against Dex's real forms, as beam-test-support's e2e `Browser` does --
 * `GET` the page, `POST` the form it serves, follow each redirect by hand.
 *
 * Every address Dex hands out starts with its issuer, which resolves only on
 * the host, so each is moved onto [DexStack.dex] before it is followed. That
 * is the one liberty taken; the forms and the redirects are Dex's own.
 *
 * [http] is [stackClient]'s: it must follow no redirect by itself, because
 * every one is moved onto the reachable address before it is followed.
 */
public class DexBrowser(
    private val http: OkHttpClient,
) {
    private val issuer: HttpUrl = DexStack.issuer.toHttpUrl()
    private val reach: HttpUrl = DexStack.dex.toHttpUrl()
    private val issuerPath: String = issuer.encodedPath.trimEnd('/')

    /** Approve the device sign-in showing [userCode], as [account]. */
    fun approve(
        userCode: String,
        account: Account,
    ) {
        approvePage(
            onReach(
                issuer
                    .newBuilder()
                    .encodedPath("$issuerPath/device")
                    .addQueryParameter("user_code", userCode)
                    .build(),
            ),
            account,
        )
    }

    /** Approve the sign-in [verificationUriComplete] is for, as [account]. */
    fun approveComplete(
        verificationUriComplete: String,
        account: Account,
    ) {
        approvePage(onReach(verificationUriComplete.toHttpUrl()), account)
    }

    private fun approvePage(
        page: HttpUrl,
        account: Account,
    ) {
        val body =
            get(page).use { response ->
                check(response.code == HTTP_OK) { "Dex answered $page with ${response.code}" }
                response.body.string()
            }
        val action = checkNotNull(formAction(body)) { "Dex's device page has no form" }
        val userCode = checkNotNull(inputValue(body, "user_code")) { "Dex's device page has no code filled in" }
        val next =
            post(page.resolve(action)!!, FormBody.Builder().add("user_code", userCode).build()).use { response ->
                location(response, page)
            }
        val finished = throughDex(next, account)
        check(isDeviceCallback(finished)) { "Dex finished the approval at $finished, not its device callback" }
        get(finished).use { response ->
            check(response.code == HTTP_OK) { "Dex's device callback answered ${response.code}" }
        }
    }

    /**
     * Follow Dex's redirects from [start], answering its login form as
     * [account], until it sends the browser out of Dex or to its device
     * callback.
     */
    private fun throughDex(
        start: HttpUrl,
        account: Account,
    ): HttpUrl {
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
                                    .add("login", account.email)
                                    .add("password", account.password)
                                    .build()
                            post(at.resolve(action)!!, login).use { posted ->
                                check(posted.isRedirect) {
                                    "Dex refused ${account.email}'s password (answered ${posted.code})"
                                }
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

    /**
     * [url] as the emulator can dial it: the issuer's origin swapped for the
     * terminator's, and the issuer's path put back on a device callback Dex
     * sent without it (dexidp/dex#4571, documented in `dex/config.yaml`).
     */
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
    return attribute(html.substring(form), "action")
}

/** The `value` of the input named [name] in [html]. */
private fun inputValue(
    html: String,
    name: String,
): String? {
    val at = html.indexOf("name=\"$name\"").takeIf { it >= 0 } ?: return null
    val start = html.lastIndexOf("<input", at).takeIf { it >= 0 } ?: return null
    val end = html.indexOf('>', at).takeIf { it >= 0 } ?: return null
    return attribute(html.substring(start, end), "value")
}

private fun attribute(
    tag: String,
    name: String,
): String? {
    val marker = "$name=\""
    val start = tag.indexOf(marker).takeIf { it >= 0 }?.plus(marker.length) ?: return null
    val end = tag.indexOf('"', start).takeIf { it >= 0 } ?: return null
    return tag.substring(start, end).replace("&amp;", "&")
}

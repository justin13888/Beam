package dev.beam.android.e2e

import android.os.SystemClock
import dev.beam.android.testing.dex.Account
import dev.beam.android.testing.dex.DexBrowser
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response

/**
 * The server's API as a second device of the same person: signed in through
 * its own device grant, so it reads what the server recorded for them, not
 * what the app believes.
 */
internal class BeamApi(
    private val baseUrl: String,
    private val account: Account,
    private val http: OkHttpClient = e2eStackClient(),
    private val dex: DexBrowser = DexBrowser(http),
) {
    private val session: String by lazy { signIn() }

    /** Whether the server answers its health check now. */
    fun isReachable(): Boolean =
        runCatching {
            http.newCall(Request.Builder().url("$baseUrl/v1/health").build()).execute().use { it.isSuccessful }
        }.getOrDefault(false)

    /** Where the server says [account] is in [title], in seconds, if it is on their shelf. */
    fun resumePositionSecs(title: String): Double? {
        val shelf =
            authorized("$baseUrl/v1/continue-watching").use { response ->
                check(response.isSuccessful) { "GET /v1/continue-watching answered ${response.code}" }
                Json.parseToJsonElement(response.body.string()).jsonObject
            }
        return shelf
            .getValue("items")
            .jsonArray
            .map { it.jsonObject }
            .firstOrNull { it.string("title") == title }
            ?.getValue("position_secs")
            ?.jsonPrimitive
            ?.double
    }

    private fun authorized(url: String): Response =
        http
            .newCall(
                Request
                    .Builder()
                    .url(url)
                    .header("Cookie", "$SESSION_COOKIE=$session")
                    .build(),
            ).execute()

    /** The device authorization grant (RFC 8628), approved at Dex as [account]. */
    private fun signIn(): String {
        val start =
            http
                .newCall(
                    Request
                        .Builder()
                        .url("$baseUrl/v1/auth/device")
                        .post(ByteArray(0).toRequestBody(null))
                        .build(),
                ).execute()
                .use { response ->
                    check(response.isSuccessful) { "POST /v1/auth/device answered ${response.code}" }
                    Json.parseToJsonElement(response.body.string()).jsonObject
                }
        dex.approveComplete(start.string("verification_uri_complete"), account)

        val poll = buildJsonObject { put("device_handle", start.string("device_handle")) }.toString()
        return eventually("the server to mint a session for ${account.email}", timeoutMs = 120_000) {
            http
                .newCall(
                    Request
                        .Builder()
                        .url("$baseUrl/v1/auth/device/token")
                        .post(poll.toRequestBody(JSON))
                        .build(),
                ).execute()
                .use { response ->
                    val body = Json.parseToJsonElement(response.body.string()).jsonObject
                    when (response.code) {
                        HTTP_OK -> {
                            body.string("session_token")
                        }

                        HTTP_ACCEPTED -> {
                            // RFC 8628's own pacing: the server answers a poll
                            // sooner than the interval it named with slow_down.
                            val intervalSecs = body.getValue("interval_secs").jsonPrimitive.double
                            SystemClock.sleep((intervalSecs * MILLIS_PER_SECOND).toLong())
                            null
                        }

                        else -> {
                            error("POST /v1/auth/device/token answered ${response.code}: $body")
                        }
                    }
                }
        }
    }

    private companion object {
        /** The cookie a server whose own URL is `https` issues its session under. */
        const val SESSION_COOKIE = "__Host-beam_session"
        val JSON = "application/json".toMediaType()
        const val MILLIS_PER_SECOND = 1_000.0
    }
}

private fun JsonObject.string(name: String): String = getValue(name).jsonPrimitive.content

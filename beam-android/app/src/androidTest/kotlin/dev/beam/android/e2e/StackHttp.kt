package dev.beam.android.e2e

import dev.beam.android.testing.dex.stackClient
import okhttp3.OkHttpClient

/**
 * The journeys' own HTTP client, trusting the e2e stack's one certificate:
 * `:testing:dex`'s, which `:benchmark:journeys` signs in with too.
 */
internal fun e2eStackClient(): OkHttpClient = stackClient(E2eStack.certificateSha256)

internal const val HTTP_OK: Int = 200
internal const val HTTP_ACCEPTED: Int = 202

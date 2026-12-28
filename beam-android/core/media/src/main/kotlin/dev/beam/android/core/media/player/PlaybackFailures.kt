package dev.beam.android.core.media.player

import androidx.media3.common.PlaybackException
import androidx.media3.datasource.HttpDataSource
import dev.beam.android.core.ffi.BeamFailure
import dev.beam.android.core.media.R
import dev.beam.android.core.model.uiText
import dev.beam.android.core.model.verbatim

internal fun BeamFailure.asPlaybackFailure(): PlaybackFailure =
    PlaybackFailure(message = message, isRetryable = retryable, requiresSignIn = requiresSignIn)

internal fun PlaybackException.asPlaybackFailure(): PlaybackFailure {
    // Direct play means there is no server-side fallback for a file this
    // device cannot decode (ADR-0004), so a decoder failure is offered as
    // "try another source" rather than as "retry", which would fail the same
    // way every time.
    val decoderProblem = errorCode in DECODER_ERRORS
    // Media3 collapses every refusal into one error code; the status is what
    // tells a session the server no longer honours from a file this viewer
    // may no longer see, and both from a server that is merely failing.
    val status = if (errorCode == PlaybackException.ERROR_CODE_IO_BAD_HTTP_STATUS) httpStatus() else null
    val sessionRefused = status == HTTP_UNAUTHORIZED
    val accessLost = status in ACCESS_LOST_STATUSES
    val stoppedByAdmin = status == HTTP_CONFLICT
    return PlaybackFailure(
        message =
            when {
                decoderProblem -> {
                    uiText(R.string.media_playback_cannot_decode)
                }

                errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED -> {
                    uiText(R.string.media_playback_connection_lost)
                }

                // The API's own expiry message (`BeamErrors.kt`): it is the
                // same event, reached through the player's own connection
                // rather than through the core.
                sessionRefused -> {
                    uiText(dev.beam.android.core.ffi.R.string.error_session_expired)
                }

                accessLost -> {
                    uiText(R.string.media_playback_access_lost)
                }

                stoppedByAdmin -> {
                    uiText(R.string.media_playback_stopped_by_admin)
                }

                errorCode == PlaybackException.ERROR_CODE_IO_BAD_HTTP_STATUS -> {
                    uiText(R.string.media_playback_server_refused)
                }

                else -> {
                    localizedMessage?.verbatim() ?: uiText(R.string.media_playback_stopped_unexpectedly)
                }
            },
        // A refused session, a withdrawn file and a stopped stream all answer
        // the same request the same way again.
        isRetryable = !decoderProblem && !sessionRefused && !accessLost && !stoppedByAdmin,
        suggestsAnotherSource = decoderProblem,
        requiresSignIn = sessionRefused,
    )
}

/**
 * A stream refused with `401` while the core found the session still
 * honoured: the refusal came from something in front of the server, such as
 * a proxy, so it is the generic refusal a retry may get past, not an expiry.
 */
internal fun streamRefusedWithSessionHonoured(): PlaybackFailure =
    PlaybackFailure(message = uiText(R.string.media_playback_server_refused), isRetryable = true)

/**
 * Whether what failed is reaching the server or its answer, rather than the
 * file or the decoder. Every way a server refuses a client certificate looks
 * like one of these.
 */
internal fun PlaybackException.isFromTheConnection(): Boolean = errorCode in IO_ERRORS

/** Media3 numbers its error codes by class; the 2000s are input and output. */
private val IO_ERRORS =
    PlaybackException.ERROR_CODE_IO_UNSPECIFIED until PlaybackException.ERROR_CODE_PARSING_CONTAINER_MALFORMED

/**
 * The HTTP status behind this failure, if a server answered with one.
 *
 * Searched down the cause chain rather than read off the direct cause alone,
 * so a loader that wraps the data source's exception once more does not turn
 * a 401 back into a generic refusal. Bounded, because nothing guarantees a
 * cause chain is acyclic.
 */
private fun PlaybackException.httpStatus(): Int? =
    generateSequence(cause) { it.cause }
        .take(MAX_CAUSE_DEPTH)
        .filterIsInstance<HttpDataSource.InvalidResponseCodeException>()
        .firstOrNull()
        ?.responseCode

private const val MAX_CAUSE_DEPTH = 8

private const val HTTP_UNAUTHORIZED = 401

/** `stream-stopped`, the only conflict a stream answers with. */
private const val HTTP_CONFLICT = 409

/**
 * The statuses that mean this viewer can no longer reach this file: refused
 * it outright, or no longer served it. The session was accepted, so signing in
 * again would not help.
 */
private val ACCESS_LOST_STATUSES = setOf(403, 404)

/**
 * The failures that are the connection rather than the file or the server: a
 * start failure under one of these is counted as `network`, anything else as
 * `other`. A bad HTTP status is the server answering, so it is not here.
 */
internal val NETWORK_ERRORS =
    setOf(
        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED,
        PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT,
    )

private val DECODER_ERRORS =
    setOf(
        PlaybackException.ERROR_CODE_DECODER_INIT_FAILED,
        PlaybackException.ERROR_CODE_DECODER_QUERY_FAILED,
        PlaybackException.ERROR_CODE_DECODING_FAILED,
        PlaybackException.ERROR_CODE_DECODING_FORMAT_EXCEEDS_CAPABILITIES,
        PlaybackException.ERROR_CODE_DECODING_FORMAT_UNSUPPORTED,
    )

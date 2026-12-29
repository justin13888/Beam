package dev.beam.android.core.media.player

import androidx.media3.common.PlaybackException
import androidx.media3.datasource.HttpDataSource
import dev.beam.android.core.ffi.BeamFailure
import dev.beam.android.core.media.R
import dev.beam.android.core.model.uiText
import dev.beam.android.core.model.verbatim
import uniffi.beam_client_core.ReadFailure
import uniffi.beam_client_core.StopCause
import uniffi.beam_client_core.readFailureForStatus

internal fun BeamFailure.asPlaybackFailure(): PlaybackFailure =
    PlaybackFailure(message = message, isRetryable = retryable, requiresSignIn = requiresSignIn)

internal fun PlaybackException.asPlaybackFailure(): PlaybackFailure {
    // Direct play means there is no server-side fallback for a file this
    // device cannot decode (ADR-0004), so a decoder failure is offered as
    // "try another source" rather than as "retry", which would fail the same
    // way every time.
    if (errorCode in DECODER_ERRORS) {
        return PlaybackFailure(
            message = uiText(R.string.media_playback_cannot_decode),
            isRetryable = false,
            suggestsAnotherSource = true,
        )
    }
    // Media3 collapses every refusal into one error code; the status is what
    // tells a session the server no longer honours from a file this viewer
    // may no longer see, and both from a server that is merely failing.
    if (errorCode == PlaybackException.ERROR_CODE_IO_BAD_HTTP_STATUS) {
        val status = httpStatus() ?: return streamRefusedWithSessionHonoured()
        return stopCauseOf(status).asPlaybackFailure(this)
    }
    if (errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED) {
        return PlaybackFailure(message = uiText(R.string.media_playback_connection_lost), isRetryable = true)
    }
    return PlaybackFailure(
        message = localizedMessage?.verbatim() ?: uiText(R.string.media_playback_stopped_unexpectedly),
        isRetryable = true,
    )
}

/** Why the core's recovery rule gave up, where [error] was the last failure. */
internal fun StopCause.asPlaybackFailure(error: Throwable): PlaybackFailure {
    val status = error.httpStatus()
    return PlaybackFailure(
        message =
            when {
                // The API's own expiry message (`BeamErrors.kt`): it is the
                // same event, reached through the player's own connection
                // rather than through the core.
                status == HTTP_UNAUTHORIZED -> uiText(dev.beam.android.core.ffi.R.string.error_session_expired)

                status == HTTP_CONFLICT -> uiText(R.string.media_playback_stopped_by_admin)

                this == StopCause.UNREACHABLE -> uiText(R.string.media_playback_unreachable)

                this == StopCause.SERVER_ERROR -> uiText(R.string.media_playback_server_failing)

                this == StopCause.REFUSED -> uiText(R.string.media_playback_access_lost)

                else -> uiText(R.string.media_playback_missing)
            },
        // A refused session, a withdrawn file and a stopped stream all answer
        // the same request the same way again.
        isRetryable = status !in FINAL_STATUSES,
        requiresSignIn = status == HTTP_UNAUTHORIZED,
    )
}

private fun stopCauseOf(status: Int): StopCause =
    when (readFailureForStatus(status.toUShort())) {
        ReadFailure.NO_ANSWER -> StopCause.UNREACHABLE
        ReadFailure.SERVER_ERROR -> StopCause.SERVER_ERROR
        ReadFailure.REFUSED -> StopCause.REFUSED
        ReadFailure.MISSING -> StopCause.MISSING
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
internal fun Throwable.httpStatus(): Int? =
    causes()
        .filterIsInstance<HttpDataSource.InvalidResponseCodeException>()
        .firstOrNull()
        ?.responseCode

/** This, then what caused it, and so on. */
internal fun Throwable.causes(): Sequence<Throwable> = generateSequence(this) { it.cause }.take(MAX_CAUSE_DEPTH)

private const val MAX_CAUSE_DEPTH = 8

private const val HTTP_UNAUTHORIZED = 401

/** `stream-stopped`, the only conflict a stream answers with. */
private const val HTTP_CONFLICT = 409

/** The statuses that would answer the same request the same way again. */
private val FINAL_STATUSES = setOf(HTTP_UNAUTHORIZED, 403, 404, HTTP_CONFLICT)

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

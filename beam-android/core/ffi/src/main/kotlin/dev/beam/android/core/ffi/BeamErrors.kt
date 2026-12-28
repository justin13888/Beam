package dev.beam.android.core.ffi

import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.pluralText
import dev.beam.android.core.model.uiText
import dev.beam.android.core.model.verbatim
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.ClientCertificateProblem
import java.text.DateFormat
import java.util.Date

/**
 * A failure, already phrased for a person.
 *
 * @property message what to show.
 * @property retryable whether offering a retry would be honest.
 * @property requiresSignIn whether the right response is to send the user to
 *   sign in rather than to show an error at all.
 */
public data class BeamFailure(
    val message: UiText,
    val retryable: Boolean,
    val requiresSignIn: Boolean = false,
)

/**
 * Turn a core error into something a screen can render.
 *
 * The *message* is decided here, because it is UI copy; it is a [UiText]
 * naming a resource, so it is read in the viewer's language when it is drawn. Whether a retry is
 * honest is decided by the core, through `isRetryable`: `Network` and `Server`
 * carry the verdict on the error itself, and the rest are the core's table.
 * This file used to keep its own copy of that table, and offered a retry for
 * every `Server` status -- including a 415 or a 422, which three operations
 * declare, where resending the same refused body fails identically forever.
 */
public fun BeamException.toFailure(): BeamFailure =
    BeamFailure(
        message =
            if (isAboutClientCertificate()) {
                UiText.Joined(listOf(sentence(), uiText(R.string.error_client_certificate_choose_in_settings)))
            } else {
                sentence()
            },
        retryable = isRetryable(),
        requiresSignIn = this is BeamException.Unauthenticated || this is BeamException.SessionExpired,
    )

/**
 * What to tell the viewer.
 *
 * Deliberately exhaustive over [BeamException] rather than falling back to
 * `toString()`: an error surfaced to a user should read as a sentence about
 * their situation, not as a debug representation of ours.
 *
 * The bare sentence, for a screen that offers the way out itself;
 * [toFailure] adds where to find it.
 */
public fun BeamException.sentence(): UiText =
    when (this) {
        is BeamException.NoActiveServer -> {
            uiText(R.string.error_no_active_server)
        }

        is BeamException.UnknownServer -> {
            uiText(R.string.error_unknown_server)
        }

        is BeamException.InvalidServerUrl -> {
            uiText(R.string.error_invalid_server_url)
        }

        is BeamException.PlainHttpRefused -> {
            uiText(R.string.error_plain_http_refused)
        }

        is BeamException.Unauthenticated -> {
            uiText(R.string.error_unauthenticated)
        }

        is BeamException.SessionExpired -> {
            uiText(R.string.error_session_expired)
        }

        // Not a permission the account lacks: the change is refused to an old
        // sign-in, and works after a new one.
        is BeamException.Forbidden -> {
            if (code.endsWith("#recent-sign-in-required")) {
                uiText(R.string.error_recent_sign_in)
            } else {
                uiText(R.string.error_forbidden)
            }
        }

        // These two already carry the server's own explanation, which is more
        // specific than anything this layer could substitute for it.
        is BeamException.NotFound -> {
            detail.verbatim()
        }

        is BeamException.BadRequest -> {
            detail.verbatim()
        }

        is BeamException.RateLimited -> {
            // Saturated rather than truncated: a wait beyond Int.MAX_VALUE
            // seconds still reads as "a very long time", never as a negative.
            val seconds = retryAfterSecs.coerceAtMost(Int.MAX_VALUE.toULong()).toInt()
            pluralText(R.plurals.error_rate_limited, seconds)
        }

        is BeamException.Server -> {
            uiText(R.string.error_server)
        }

        is BeamException.Network -> {
            uiText(R.string.error_network)
        }

        is BeamException.UntrustedCertificate -> {
            uiText(R.string.error_untrusted_certificate)
        }

        is BeamException.ClientCertificateRequired -> {
            uiText(R.string.error_client_certificate_required, host)
        }

        is BeamException.ClientCertificateRejected -> {
            reason.sentence(host)
        }

        is BeamException.Protocol -> {
            uiText(R.string.error_protocol)
        }

        is BeamException.Storage -> {
            uiText(R.string.error_storage)
        }
    }

/** Whether choosing another client certificate is what would put this right. */
public fun BeamException.isAboutClientCertificate(): Boolean =
    this is BeamException.ClientCertificateRequired || this is BeamException.ClientCertificateRejected

private fun ClientCertificateProblem.sentence(host: String): UiText =
    when (this) {
        is ClientCertificateProblem.Unavailable -> {
            uiText(R.string.error_client_certificate_unavailable, host)
        }

        is ClientCertificateProblem.Unusable -> {
            uiText(R.string.error_client_certificate_unusable, host)
        }

        is ClientCertificateProblem.Expired -> {
            uiText(
                R.string.error_client_certificate_expired,
                host,
                DateFormat.getDateInstance().format(Date(notAfterUnix * MILLIS_PER_SECOND)),
            )
        }

        is ClientCertificateProblem.Refused -> {
            uiText(R.string.error_client_certificate_refused, host)
        }
    }

private const val MILLIS_PER_SECOND = 1_000L

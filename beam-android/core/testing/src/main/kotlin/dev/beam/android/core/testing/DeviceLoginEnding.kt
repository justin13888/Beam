package dev.beam.android.core.testing

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.awaitCancellation
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.DeviceLoginPrompt
import uniffi.beam_client_core.UserSummary

/** Where an awaited device login ends, for [FakeServerRepository.deviceLogin]. */
public sealed interface DeviceLoginEnding {
    /** The viewer approved: signed in as [user]. */
    public data class Approved(
        public val user: UserSummary,
    ) : DeviceLoginEnding

    /** The flow ended with [failure]: a refusal, an expiry, an unknown flow. */
    public data class Fails(
        public val failure: BeamException,
    ) : DeviceLoginEnding

    /** Nobody answers: the wait lasts until it is cancelled. */
    public data object Unanswered : DeviceLoginEnding
}

/** The device logins a [FakeServerRepository] was asked to wait for. */
internal class DeviceLoginWaits {
    var awaited: Int = 0
        private set

    var cancelled: Int = 0
        private set

    /** Who [ending] signs in, where it does. */
    suspend fun await(ending: DeviceLoginEnding): UserSummary {
        awaited += 1
        return when (ending) {
            is DeviceLoginEnding.Approved -> {
                ending.user
            }

            is DeviceLoginEnding.Fails -> {
                throw ending.failure
            }

            DeviceLoginEnding.Unanswered -> {
                try {
                    awaitCancellation()
                } catch (failure: CancellationException) {
                    cancelled += 1
                    throw failure
                }
            }
        }
    }
}

/** What the fake server's device login asks the viewer to do. */
internal fun deviceLoginPrompt(): DeviceLoginPrompt =
    DeviceLoginPrompt(
        deviceHandle = "handle-1",
        userCode = "BCDF-GHJK",
        verificationUri = "https://idp.test/device",
        verificationUriComplete = null,
        expiresInSecs = 600uL,
        intervalSecs = 5u,
    )

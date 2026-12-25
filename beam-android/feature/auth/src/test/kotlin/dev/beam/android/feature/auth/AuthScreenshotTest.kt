package dev.beam.android.feature.auth

import androidx.compose.ui.test.junit4.createComposeRule
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.ScreenVariantRule
import dev.beam.android.core.testing.ScreenshotCase
import dev.beam.android.core.testing.ScreenshotMatrix
import dev.beam.android.core.testing.captureScreen
import dev.beam.android.core.testing.offlineFailure
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.ClientCertificateProblem
import uniffi.beam_client_core.DeviceLoginPrompt

/**
 * Sign-in, in every state each of its screens has, across the screenshot
 * matrix (#532).
 *
 * Three screens: the address form every sign-in starts from; the browser
 * sign-in it hands off to, whose page is the identity provider's but whose
 * frame -- the way to a code instead, and an error above it -- is this app's;
 * and a device code waiting for approval.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
class AuthScreenshotTest(
    private val screen: AuthScreen,
    private val case: ScreenshotCase,
) {
    @get:Rule(order = 0)
    val variant = ScreenVariantRule(case.variant)

    @get:Rule(order = 1)
    val composeRule = createComposeRule()

    @Test
    fun screenshot() {
        composeRule.captureScreen(screen.slug, case) { state ->
            AuthScreen(
                state = screen.stateIn(state),
                onAddressChange = {},
                onConnect = {},
                onConnectExisting = {},
                onForget = {},
                onAcceptCertificate = {},
                onDeclineCertificate = {},
                onSessionCookie = {},
                onSignInCancelled = {},
                onSignedIn = {},
            )
        }
    }

    /** One of sign-in's screens, and the states it can be in. */
    enum class AuthScreen(
        val slug: String,
        val states: Set<ScreenState>,
    ) {
        /** The address form: connecting is its loading state, no known server its empty one. */
        AddressForm("auth", ScreenState.entries.toSet()) {
            override fun stateIn(state: ScreenState): AuthUiState =
                when (state) {
                    ScreenState.Loading -> knownServersForm.copy(isConnecting = true)
                    ScreenState.Empty -> AuthUiState()
                    ScreenState.Error -> knownServersForm.copy(error = offlineFailure().message)
                    ScreenState.Content -> knownServersForm
                }
        },

        /** The browser sign-in's frame; the page it holds never loads here. */
        Browser("auth-browser", setOf(ScreenState.Error, ScreenState.Content)) {
            override fun stateIn(state: ScreenState): AuthUiState =
                when (state) {
                    ScreenState.Error -> browser.copy(error = offlineFailure().message)
                    ScreenState.Content -> browser
                    ScreenState.Loading, ScreenState.Empty -> error("the browser sign-in has no $state state")
                }
        },

        /** Waiting for the system browser, already opened: opening it is not this test's to do. */
        SystemBrowser("auth-system-browser", setOf(ScreenState.Error, ScreenState.Content)) {
            override fun stateIn(state: ScreenState): AuthUiState =
                when (state) {
                    ScreenState.Error -> systemBrowser.copy(error = offlineFailure().message)
                    ScreenState.Content -> systemBrowser
                    ScreenState.Loading, ScreenState.Empty -> error("waiting for the browser has no $state state")
                }
        },

        /**
         * A device code waiting for approval. Waiting is all it does: a code
         * that is refused or expires returns to the address form with the
         * error, which that screen's error state shows.
         */
        DeviceCode("auth-device-code", setOf(ScreenState.Content)) {
            override fun stateIn(state: ScreenState): AuthUiState =
                when (state) {
                    ScreenState.Content -> devicePrompt
                    else -> error("the device code has no $state state")
                }
        },

        /** The prompt over the address form when the client certificate will not do. */
        ClientCertificate("auth-client-certificate", setOf(ScreenState.Error)) {
            override fun stateIn(state: ScreenState): AuthUiState =
                when (state) {
                    ScreenState.Error -> clientCertificatePrompt
                    else -> error("the client certificate prompt has no $state state")
                }
        },
        ;

        abstract fun stateIn(state: ScreenState): AuthUiState

        override fun toString(): String = slug
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}-{1}")
        fun cases(): List<Array<Any>> =
            AuthScreen.entries.flatMap { screen ->
                ScreenshotMatrix.cases(screen.states).map { arrayOf(screen, it) }
            }
    }
}

/** The address form with two known servers and an address typed. */
internal val knownServersForm =
    AuthUiState(
        knownServers =
            listOf(
                Fixtures.server(),
                Fixtures.server(id = "https://cabin.local:8000", displayName = "Cabin", isActive = false),
            ),
        address = "beam.local:8000",
        serverId = "https://beam.local:8000",
    )

/** A server that turned the chosen client certificate down. */
internal val clientCertificatePrompt =
    knownServersForm.withFailure(
        BeamException.ClientCertificateRejected("beam.local", ClientCertificateProblem.Refused),
    )

/** The browser sign-in, pointed at the identity provider. */
internal val browser =
    AuthUiState(
        address = "beam.local:8000",
        loginUrl = "https://idp.test/authorize",
        serverId = "https://beam.local:8000",
    )

/** The system browser out on the sign-in page. */
internal val systemBrowser =
    AuthUiState(
        address = "beam.local:8000",
        browserLogin = SystemBrowserLogin("https://beam.local:8000/v1/auth/login", isOpened = true),
        serverId = "https://beam.local:8000",
    )

/** A device code waiting for approval. */
internal val devicePrompt =
    AuthUiState(
        devicePrompt =
            DeviceLoginPrompt(
                deviceHandle = "handle-1",
                userCode = "BCDF-GHJK",
                verificationUri = "https://idp.test/device",
                verificationUriComplete = null,
                expiresInSecs = 600uL,
                intervalSecs = 5u,
            ),
    )

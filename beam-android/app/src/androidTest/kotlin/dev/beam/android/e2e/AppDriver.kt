package dev.beam.android.e2e

import android.content.Intent
import android.view.KeyEvent
import androidx.annotation.StringRes
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import dev.beam.android.R as AppR
import dev.beam.android.feature.auth.R as AuthR
import dev.beam.android.feature.detail.R as DetailR
import dev.beam.android.feature.downloads.R as DownloadsR
import dev.beam.android.feature.player.R as PlayerR
import dev.beam.android.feature.settings.R as SettingsR

/**
 * The viewer's hands: every journey drives the app through this, by what the
 * screen says, never by reaching into a view model.
 *
 * The labels are read from the app's own resources, so a reworded button
 * changes what is looked for rather than breaking every journey at once.
 * Every wait is on something drawn or something the server answers; none is
 * on time passing.
 */
internal class AppDriver(
    private val compose: ComposeTestRule,
    private val screens: Screens,
) {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val device: UiDevice = UiDevice.getInstance(instrumentation)

    fun string(
        @StringRes id: Int,
        vararg arguments: Any,
    ): String = context.getString(id, *arguments)

    // --- Finding and waiting -------------------------------------------------

    fun exists(matcher: SemanticsMatcher): Boolean = compose.onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty()

    fun waitFor(
        matcher: SemanticsMatcher,
        timeoutMs: Long = UI_TIMEOUT_MS,
    ) {
        compose.waitUntil("${matcher.description} to be drawn", timeoutMs) { exists(matcher) }
    }

    fun waitUntil(
        what: String,
        timeoutMs: Long = UI_TIMEOUT_MS,
        condition: () -> Boolean,
    ) {
        compose.waitUntil(what, timeoutMs, condition)
    }

    fun click(matcher: SemanticsMatcher) {
        compose.onAllNodes(matcher).onFirst().performClick()
    }

    fun capture(step: String) {
        compose.waitForIdle()
        screens.capture(step)
    }

    /** A control that does something, labelled [label] exactly. */
    fun button(label: String): SemanticsMatcher = hasText(label) and hasClickAction()

    /** A destination in the navigation bar or rail. */
    fun tab(
        @StringRes label: Int,
    ): SemanticsMatcher = hasText(string(label)) and hasClickAction()

    /** A poster card, whose description leads with its title. */
    fun card(title: String): SemanticsMatcher = hasContentDescription(title, substring = true) and hasClickAction()

    // --- Signing in ----------------------------------------------------------

    /** Whether the app is asking which server to connect to. */
    fun isAskingForServer(): Boolean = exists(hasSetTextAction() and hasText(string(AuthR.string.auth_server_address)))

    /**
     * Connect to [server], accept its self-signed certificate, and sign in
     * with a code that [account] approves at Dex.
     */
    fun signIn(
        server: String,
        account: Account,
        dex: DexBrowser,
    ) {
        val address = hasSetTextAction() and hasText(string(AuthR.string.auth_server_address))
        waitFor(address)
        compose.onNode(address).performTextInput(server)
        capture("address")
        click(button(string(AuthR.string.auth_connect)))

        // A phone has a browser, so sign-in opens it and offers the code as
        // the second way in; without one the code comes first. The
        // certificate is asked about by the first request that meets it --
        // the code's, here -- and accepting it starts sign-in over.
        val trust = button(string(AuthR.string.auth_trust_accept))
        val withCode = button(string(AuthR.string.auth_sign_in_with_code))
        var trusted = false
        while (!exists(UserCode)) {
            waitUntil("the browser, the certificate or the device code", NETWORK_TIMEOUT_MS) {
                exists(trust) || exists(withCode) || exists(UserCode)
            }
            when {
                exists(trust) -> {
                    check(!trusted) { "the certificate was asked about again after it was accepted" }
                    capture("certificate")
                    click(trust)
                    trusted = true
                    waitUntil("the certificate prompt to close") { !exists(trust) }
                }

                exists(withCode) -> {
                    capture(if (trusted) "browser-trusted" else "browser")
                    click(withCode)
                    waitUntil("the code or the certificate", NETWORK_TIMEOUT_MS) { exists(trust) || exists(UserCode) }
                }
            }
        }
        check(trusted) { "the self-signed certificate was never asked about" }
        capture("code")
        val code =
            compose
                .onNode(UserCode)
                .fetchSemanticsNode()
                .config[SemanticsProperties.Text]
                .first { USER_CODE.matches(it.text) }
                .text
        dex.approve(code, account)

        val approving = hasText(string(AuthR.string.auth_approve_device))
        waitUntil("the device sign-in to be approved", NETWORK_TIMEOUT_MS) { !exists(approving) }
    }

    // --- Browsing ------------------------------------------------------------

    /** Libraries, then [library], then [title]'s card: its detail page. */
    fun openTitle(
        title: String,
        library: String = E2eStack.LIBRARY,
    ) {
        click(tab(AppR.string.nav_libraries))
        val row = hasText(library) and hasClickAction()
        waitFor(row, NETWORK_TIMEOUT_MS)
        capture("libraries")
        click(row)
        waitFor(card(title), NETWORK_TIMEOUT_MS)
        capture("library")
        click(card(title))
        waitFor(playAction(), NETWORK_TIMEOUT_MS)
        capture("detail")
    }

    /** The detail page's main action: play, or resume once there is progress. */
    fun playAction(): SemanticsMatcher =
        button(string(DetailR.string.detail_action_play)) or button(string(DetailR.string.detail_action_resume))

    /** The detail page's download button. */
    fun downloadAction(): SemanticsMatcher =
        hasContentDescription(string(DetailR.string.detail_download_for_offline)) and hasClickAction()

    fun downloadedSection(): SemanticsMatcher = hasText(string(DownloadsR.string.downloads_section_downloaded))

    // --- The player ----------------------------------------------------------

    private val scrubber: SemanticsMatcher
        get() = hasContentDescription(string(PlayerR.string.player_position))

    private val pauseButton: SemanticsMatcher
        get() = hasContentDescription(string(PlayerR.string.player_pause)) and hasClickAction()

    private val playButton: SemanticsMatcher
        get() = hasContentDescription(string(PlayerR.string.player_play)) and hasClickAction()

    /**
     * Wait for the player to be playing.
     *
     * The controls hide themselves once playback is under way, so "playing"
     * is the pause button showing or the controls having gone -- on a screen
     * that opened with them up, which is how the player always opens.
     */
    fun awaitPlaying() {
        waitFor(scrubber, NETWORK_TIMEOUT_MS)
        waitUntil("playback to start", NETWORK_TIMEOUT_MS) { exists(pauseButton) || !exists(scrubber) }
    }

    /**
     * Pause with the media key, as a headset or a keyboard would: the key
     * reaches the player through its media session whether or not the
     * controls are showing. Then bring the controls up -- paused, they stay.
     */
    fun pause() {
        device.pressKeyCode(KeyEvent.KEYCODE_MEDIA_PAUSE)
        showControls()
        waitFor(playButton)
    }

    /** Play again with the media key. */
    fun resume() {
        device.pressKeyCode(KeyEvent.KEYCODE_MEDIA_PLAY)
        awaitPlaying()
    }

    /** Tap the picture if the controls are hidden, which brings them back. */
    fun showControls() {
        if (exists(scrubber)) return
        // Away from the middle, where the play button is drawn once the
        // controls are up.
        compose.onRoot().performTouchInput { click(Offset(width / 2f, height / 4f)) }
        waitFor(scrubber)
    }

    fun skipForward() {
        click(hasContentDescription(string(PlayerR.string.player_fast_forward)) and hasClickAction())
    }

    fun closePlayer() {
        click(hasContentDescription(string(PlayerR.string.player_close)) and hasClickAction())
    }

    /**
     * Where the scrubber says playback is, in whole seconds: the first time
     * in its state, "1:04 of 3:00".
     */
    fun positionSecs(): Long {
        showControls()
        val state =
            checkNotNull(
                compose
                    .onNode(scrubber)
                    .fetchSemanticsNode()
                    .config
                    .getOrNull(SemanticsProperties.StateDescription),
            ) {
                "the scrubber has no position yet"
            }
        return parseTimecode(state.substringBefore(' '))
    }

    // --- The system around the app -------------------------------------------

    /** Leave the app for the home screen, as the home gesture does. */
    fun pressHome() {
        device.pressHome()
        check(device.wait(Until.hasObject(By.pkg(device.launcherPackageName).depth(0)), SYSTEM_TIMEOUT_MS)) {
            "the home screen did not come up"
        }
    }

    /** Come back to the app from the launcher, onto the task it left. */
    fun returnToApp() {
        val launch =
            checkNotNull(context.packageManager.getLaunchIntentForPackage(context.packageName)) {
                "the app has no launcher activity"
            }
        context.startActivity(launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        check(device.wait(Until.hasObject(By.pkg(context.packageName).depth(0)), SYSTEM_TIMEOUT_MS)) {
            "the app did not come back to the front"
        }
    }

    /**
     * Cut every network the device has. The emulator's only way to its host is
     * the network, so this is the stack gone as far as the app can tell.
     */
    fun cutNetwork() {
        shell("cmd connectivity airplane-mode enable")
        shell("svc wifi disable")
        shell("svc data disable")
    }

    fun restoreNetwork() {
        shell("svc data enable")
        shell("svc wifi enable")
        shell("cmd connectivity airplane-mode disable")
    }

    // --- Settings ------------------------------------------------------------

    /** Settings, scrolled to [target]. */
    fun openSettingsAt(target: SemanticsMatcher) {
        click(tab(AppR.string.nav_settings))
        waitFor(hasScrollToNodeAction())
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(target)
        waitFor(target)
    }

    /** The servers section's add action. */
    fun addServerAction(): SemanticsMatcher = button(string(SettingsR.string.settings_add))

    /** The row for the server at [baseUrl], which its supporting line names. */
    fun serverRow(baseUrl: String): SemanticsMatcher = hasText(baseUrl, substring = true) and hasClickAction()

    companion object {
        /** A screen with nothing to fetch draws well inside this. */
        const val UI_TIMEOUT_MS: Long = 15_000

        /** A screen waiting on the server or Dex, on a slow emulator. */
        const val NETWORK_TIMEOUT_MS: Long = 90_000

        /** The launcher, an activity coming forward. */
        const val SYSTEM_TIMEOUT_MS: Long = 15_000
    }
}

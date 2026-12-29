package dev.beam.android.feature.admin

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextReplacement
import dev.beam.android.core.testing.FakeAdminRepository
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.UploadLimits
import java.util.Locale

/** The upload limits page over a server that holds them, as an operator uses it. */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-mdpi")
class UploadLimitsTest {
    @get:Rule
    val compose = createComposeRule()

    private val admin = FakeAdminRepository()
    private val locale = Locale.getDefault()

    @After
    fun tearDown() = Locale.setDefault(locale)

    private fun open() {
        val viewModel = UploadLimitsViewModel(admin)
        compose.setContent {
            val state by viewModel.state.collectAsState()
            UploadLimitsScreen(
                state = state,
                onBack = {},
                onRefresh = viewModel::refresh,
                onType = viewModel::type,
                onSave = viewModel::save,
                onRemove = viewModel::remove,
                onUseConfigured = viewModel::useConfigured,
                onMessageShown = viewModel::clearMessage,
            )
        }
    }

    private fun node(text: String) =
        compose
            .onNode(hasScrollAction() and !hasText(SERVER) and !hasText(PER_USER))
            .performScrollToNode(hasText(text))
            .let { compose.onNodeWithText(text) }

    private fun type(
        field: String,
        text: String,
    ) = node(field).performTextReplacement(text)

    private fun tap(button: String) {
        node(button).performClick()
        compose.waitForIdle()
    }

    private fun assertRefused(
        field: String,
        refusal: String = REFUSED,
    ) {
        node(field).assert(SemanticsMatcher.expectValue(SemanticsProperties.Error, refusal))
    }

    private fun assertNotRefused(field: String) {
        node(field).assert(SemanticsMatcher.keyNotDefined(SemanticsProperties.Error))
    }

    @Test
    fun `it shows the limits in force, and that a change reaches running streams`() {
        admin.uploadLimitsInForce = UploadLimits(serverKbps = 7_500u, perUserKbps = null)
        open()

        node(SERVER).assertTextContains("7.5")
        compose.onNodeWithText("In force: 7.5 Mbit/s.", substring = true, useUnmergedTree = true).assertExists()
        compose.onNodeWithText("In force: no limit.", substring = true, useUnmergedTree = true).assertExists()
        compose.onNodeWithText("A change reaches running streams at once.", substring = true).assertExists()
        compose.onNodeWithText("Remove the per-user limit").assertDoesNotExist()
        node("Save limits").assertIsNotEnabled()
    }

    @Test
    fun `saving sends the limit typed beside the one left alone`() {
        open()

        type(SERVER, "32.5")
        tap("Save limits")

        assertEquals(listOf(UploadLimits(32_500u, 4_000u)), admin.uploadLimitCalls)
        compose.onNodeWithText("Upload limits saved.").assertExists()
        compose.onNodeWithText("In force: 32.5 Mbit/s.", substring = true, useUnmergedTree = true).assertExists()
        node("Save limits").assertIsNotEnabled()
    }

    @Test
    fun `a field left blank is saved as no limit`() {
        open()

        type(PER_USER, "")
        tap("Save limits")

        assertEquals(UploadLimits(20_000u, null), admin.uploadLimitsInForce)
    }

    @Test
    fun `removing one limit keeps the other, and what is typed in its field`() {
        open()

        type(PER_USER, "9")
        tap("Remove the whole-server limit")

        assertEquals(listOf(UploadLimits(null, 4_000u)), admin.uploadLimitCalls)
        node(PER_USER).assertTextContains("9")
        compose.onNodeWithText("Remove the whole-server limit").assertDoesNotExist()

        tap("Remove the per-user limit")

        assertEquals(UploadLimits(null, null), admin.uploadLimitsInForce)
    }

    @Test
    fun `it returns to the configured limits, whatever is typed`() {
        admin.uploadLimitsInForce = UploadLimits(serverKbps = null, perUserKbps = 8_000u)
        open()

        type(SERVER, "3")
        tap("Use the configured limits")

        assertEquals(admin.configuredUploadLimits, admin.uploadLimitsInForce)
        assertEquals(emptyList<UploadLimits>(), admin.uploadLimitCalls)
        node(SERVER).assertTextContains("20")
        node(PER_USER).assertTextContains("4")
    }

    @Test
    fun `a limit the server refuses is named at its own field until it is changed`() {
        open()

        type(PER_USER, "0.4")
        tap("Save limits")

        assertEquals(listOf(UploadLimits(20_000u, 400u)), admin.uploadLimitCalls)
        assertRefused(PER_USER)
        assertNotRefused(SERVER)
        node(PER_USER).assertTextContains("0.4")

        type(PER_USER, "5")
        assertNotRefused(PER_USER)
    }

    @Test
    fun `what is no rate is refused at its field and not sent`() {
        open()

        for (text in listOf("fast", "-5", "1,000", "1e3", "9".repeat(400))) {
            type(SERVER, text)
            tap("Save limits")
            assertRefused(SERVER)
            assertNotRefused(PER_USER)
        }

        assertEquals(emptyList<UploadLimits>(), admin.uploadLimitCalls)
    }

    @Test
    fun `a rate is read and shown with the device's decimal separator`() {
        Locale.setDefault(Locale.GERMANY)
        admin.uploadLimitsInForce = UploadLimits(serverKbps = 7_500u, perUserKbps = null)
        open()

        node(SERVER).assertTextContains("7,5")
        type(SERVER, "12,25")
        tap("Save limits")

        assertEquals(listOf(UploadLimits(12_250u, null)), admin.uploadLimitCalls)
    }

    @Test
    fun `the range a refusal names can be typed as it is written`() {
        Locale.setDefault(Locale.GERMANY)
        open()

        type(SERVER, "0.5")
        tap("Save limits")
        assertRefused(SERVER, "Enter 0,5 to 100000, or leave it blank for no limit.")

        type(SERVER, "0,5")
        type(PER_USER, "100000")
        tap("Save limits")

        assertEquals(UploadLimits(500u, 100_000_000u), admin.uploadLimitsInForce)
    }

    @Test
    fun `a change that fails says so and keeps what was typed`() {
        open()
        type(SERVER, "9")
        admin.failWith = OFFLINE

        tap("Save limits")

        compose.onNodeWithText("The upload limits could not be changed.", substring = true).assertExists()
        node(SERVER).assertTextContains("9")
        assertNotRefused(SERVER)
        node("Save limits").assertIsEnabled()
    }

    @Test
    fun `limits that cannot be read are read again on a retry`() {
        admin.failWith = OFFLINE
        open()
        compose.onNodeWithText(SERVER).assertDoesNotExist()

        admin.failWith = null
        compose.onNodeWithText("Try again").performClick()

        node(SERVER).assertTextContains("20")
    }

    private companion object {
        const val SERVER = "Whole server (Mbit/s)"
        const val PER_USER = "Each user (Mbit/s)"
        const val REFUSED = "Enter 0.5 to 100000, or leave it blank for no limit."
        val OFFLINE = BeamException.Network("offline", retryable = true)
    }
}

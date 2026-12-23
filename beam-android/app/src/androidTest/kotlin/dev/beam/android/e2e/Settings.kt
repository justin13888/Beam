package dev.beam.android.e2e

import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isOff
import androidx.compose.ui.test.isOn
import androidx.compose.ui.test.isToggleable
import dev.beam.android.feature.settings.R as SettingsR

// What the journeys do in Settings, by what the screen says.

/**
 * Turn on software decoding, as a viewer would. An emulator has no hardware
 * decoder, so without it every title reads as unavailable.
 */
internal fun AppDriver.allowSoftwareDecoding() {
    val row = hasText(string(SettingsR.string.settings_software_decode)) and isToggleable()
    openSettingsAt(row)
    if (exists(row and isOff())) click(row)
    waitFor(row and isOn())
}

/** The servers section's add action. */
internal fun AppDriver.addServerAction(): SemanticsMatcher = button(string(SettingsR.string.settings_add))

/** The row for the server at [baseUrl], which its supporting line names. */
internal fun AppDriver.serverRow(baseUrl: String): SemanticsMatcher =
    hasText(baseUrl, substring = true) and hasClickAction()

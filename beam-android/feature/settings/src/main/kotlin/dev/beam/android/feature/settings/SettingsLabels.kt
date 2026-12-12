package dev.beam.android.feature.settings

import androidx.annotation.StringRes
import dev.beam.android.core.model.PaletteSource
import dev.beam.android.core.model.QualityPreference
import dev.beam.android.core.model.ThemeMode

@StringRes
internal fun ThemeMode.label(): Int =
    when (this) {
        ThemeMode.System -> R.string.settings_theme_system
        ThemeMode.Light -> R.string.settings_theme_light
        ThemeMode.Dark -> R.string.settings_theme_dark
    }

@StringRes
internal fun PaletteSource.label(): Int =
    when (this) {
        PaletteSource.Dynamic -> R.string.settings_palette_dynamic
        PaletteSource.Brand -> R.string.settings_palette_brand
    }

@StringRes
internal fun QualityPreference.label(): Int =
    when (this) {
        QualityPreference.Best -> R.string.settings_quality_best
        QualityPreference.MatchScreen -> R.string.settings_quality_match_screen
        QualityPreference.Smallest -> R.string.settings_quality_smallest
    }

package dev.beam.android.core.ffi.preferences

import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import dev.beam.android.core.model.PaletteSource
import dev.beam.android.core.model.QualityPreference
import dev.beam.android.core.model.SkipChoice
import dev.beam.android.core.model.SkipPreferences
import dev.beam.android.core.model.ThemeMode
import dev.beam.android.core.model.UserPreferences
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map
import javax.inject.Inject
import javax.inject.Singleton

/** The user's settings, as an observable value. */
public interface PreferencesRepository {
    /** The current preferences, re-emitted on every change. */
    public val preferences: Flow<UserPreferences>

    /** Apply a change. The lambda receives the current value. */
    public suspend fun update(transform: (UserPreferences) -> UserPreferences)

    /**
     * Whether what this device had stored was damaged and has been cleared,
     * and the viewer has not been told yet. Stored with the rest, so a restart
     * before they have seen it does not lose it.
     */
    public val storageWasReset: Flow<Boolean>

    /** The viewer has been told. */
    public suspend fun acknowledgeStorageReset()
}

/** Set by the store that replaces a damaged one; see `FfiProvidesModule.dataStore`. */
internal val StorageWasResetKey: Preferences.Key<Boolean> = booleanPreferencesKey("storage_was_reset")

@Singleton
internal class DataStorePreferencesRepository
    @Inject
    constructor(
        private val dataStore: DataStore<Preferences>,
    ) : PreferencesRepository {
        override val preferences: Flow<UserPreferences> =
            dataStore.data.map { it.toUserPreferences() }

        override suspend fun update(transform: (UserPreferences) -> UserPreferences) {
            dataStore.edit { stored ->
                val next = transform(stored.toUserPreferences())
                stored[ThemeModeKey] = next.themeMode.name
                stored[PaletteKey] = next.paletteSource.name
                stored[QualityKey] = next.quality.name
                stored[AutoPlayKey] = next.autoPlayNext
                stored[SoftwareDecodeKey] = next.allowSoftwareDecode
                stored[AudioLanguagesKey] = next.preferredAudioLanguages.joinToString(",")
                stored[CellularDownloadsKey] = next.downloadOverCellular
                val (recap, intro, credits, preview) = next.skips
                stored[SkipRecapKey] = recap.name
                stored[SkipIntroKey] = intro.name
                stored[SkipCreditsKey] = credits.name
                stored[SkipPreviewKey] = preview.name
            }
        }

        /**
         * An unrecognised stored value falls back to the default rather than
         * throwing: a downgrade after a new option ships must not make the app
         * unopenable.
         */
        private fun Preferences.toUserPreferences(): UserPreferences =
            UserPreferences(
                themeMode = this[ThemeModeKey].toEnum(ThemeMode.System),
                paletteSource = this[PaletteKey].toEnum(PaletteSource.Dynamic),
                quality = this[QualityKey].toEnum(QualityPreference.Best),
                autoPlayNext = this[AutoPlayKey] ?: true,
                allowSoftwareDecode = this[SoftwareDecodeKey] ?: false,
                preferredAudioLanguages =
                    this[AudioLanguagesKey]
                        ?.split(',')
                        ?.filter { it.isNotBlank() }
                        ?: emptyList(),
                downloadOverCellular = this[CellularDownloadsKey] ?: false,
                skips =
                    SkipPreferences(
                        recap = this[SkipRecapKey].toEnum(SkipChoice.Button),
                        intro = this[SkipIntroKey].toEnum(SkipChoice.Button),
                        credits = this[SkipCreditsKey].toEnum(SkipChoice.Button),
                        preview = this[SkipPreviewKey].toEnum(SkipChoice.Button),
                    ),
            )

        override val storageWasReset: Flow<Boolean> =
            dataStore.data.map { it[StorageWasResetKey] ?: false }

        override suspend fun acknowledgeStorageReset() {
            dataStore.edit { it.remove(StorageWasResetKey) }
        }

        private companion object {
            val ThemeModeKey = stringPreferencesKey("pref:theme_mode")
            val PaletteKey = stringPreferencesKey("pref:palette")
            val QualityKey = stringPreferencesKey("pref:quality")
            val AutoPlayKey = booleanPreferencesKey("pref:auto_play_next")
            val SoftwareDecodeKey = booleanPreferencesKey("pref:allow_software_decode")
            val AudioLanguagesKey = stringPreferencesKey("pref:audio_languages")
            val CellularDownloadsKey = booleanPreferencesKey("pref:cellular_downloads")
            val SkipRecapKey = stringPreferencesKey("pref:skip_recap")
            val SkipIntroKey = stringPreferencesKey("pref:skip_intro")
            val SkipCreditsKey = stringPreferencesKey("pref:skip_credits")
            val SkipPreviewKey = stringPreferencesKey("pref:skip_preview")

            inline fun <reified T : Enum<T>> String?.toEnum(fallback: T): T =
                this?.let { name -> enumValues<T>().firstOrNull { it.name == name } } ?: fallback
        }
    }

package dev.beam.android.core.ffi.di

import android.app.Application
import androidx.datastore.preferences.preferencesDataStoreFile
import dev.beam.android.core.ffi.preferences.DataStorePreferencesRepository
import dev.beam.android.core.ffi.storage.DataStoreKeyValueStore
import dev.beam.android.core.ffi.storage.softwareCipher
import dev.beam.android.core.model.ThemeMode
import dev.beam.android.core.model.UserPreferences
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import uniffi.beam_client_core.BeamClient

/**
 * The app's own store, opened over a file that is not a preferences file: what
 * a write cut off by a power loss or a failing disk leaves behind.
 */
@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class DamagedStorageTest {
    @Test
    fun `a damaged file opens as an empty store that says it was reset, and works again`() =
        runTest {
            val context = RuntimeEnvironment.getApplication()
            context.preferencesDataStoreFile("beam").apply {
                parentFile?.mkdirs()
                writeBytes(ByteArray(64) { 0xFF.toByte() })
            }
            val store = FfiProvidesModule.dataStore(context)
            val preferences = DataStorePreferencesRepository(store)

            assertEquals(UserPreferences(), preferences.preferences.first())
            assertTrue(preferences.storageWasReset.first())

            // Everything the app keeps here can be read and written again.
            val client = BeamClient(DataStoreKeyValueStore(store, softwareCipher()))
            assertTrue(client.restore().isEmpty())
            val added = client.addServer("beam.example.com", null)
            assertEquals(listOf(added.id), client.restore().map { it.id })
            preferences.update { it.copy(themeMode = ThemeMode.Dark) }
            assertTrue("still to be told", preferences.storageWasReset.first())

            preferences.acknowledgeStorageReset()

            assertFalse(preferences.storageWasReset.first())
            assertEquals(ThemeMode.Dark, preferences.preferences.first().themeMode)
            client.close()
        }
}

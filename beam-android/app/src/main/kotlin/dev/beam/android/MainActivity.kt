package dev.beam.android

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.getValue
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dagger.hilt.android.AndroidEntryPoint
import dev.beam.android.core.designsystem.BeamTheme
import dev.beam.android.core.model.PaletteSource
import dev.beam.android.core.model.ThemeMode
import dev.beam.android.core.ui.LocalNetworkLaunchGate
import dev.beam.android.ui.BeamApp
import dev.beam.android.ui.StorageResetNotice

/** The only activity. */
@AndroidEntryPoint
public class MainActivity : ComponentActivity() {
    private val viewModel: MainViewModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        val splash = installSplashScreen()
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        // Held until the stored session has been read, so the app opens
        // straight onto the right screen instead of showing sign-in for a
        // frame and then replacing it.
        splash.setKeepOnScreenCondition { !viewModel.state.value.isReady }

        setContent {
            val state by viewModel.state.collectAsStateWithLifecycle()

            BeamTheme(
                darkTheme =
                    when (state.preferences.themeMode) {
                        ThemeMode.System -> isSystemInDarkTheme()
                        ThemeMode.Light -> false
                        ThemeMode.Dark -> true
                    },
                dynamicColor = state.preferences.paletteSource == PaletteSource.Dynamic,
            ) {
                // A stored session opens straight onto home, whose first
                // request would meet a local server before sign-in had asked
                // for the local network permission (#552). An upgrade from a
                // build that never asked is asked here, before the app shows.
                LocalNetworkLaunchGate(isReady = state.isReady, isSignedIn = state.isSignedIn) {
                    // The shell picks its start destination in its first
                    // composition, and the splash holds back drawing, not
                    // composition. So it is not composed until the stored
                    // session has been read: composed earlier, it would start
                    // on sign-in and stay there once the session arrived (#553).
                    if (state.isReady) {
                        BeamApp(
                            isSignedIn = state.isSignedIn,
                            isAdmin = state.isAdmin,
                            isSessionExpired = state.isSessionExpired,
                        )
                        if (state.storageWasReset) {
                            StorageResetNotice(onDismiss = viewModel::acknowledgeStorageReset)
                        }
                    }
                }
            }
        }
    }
}

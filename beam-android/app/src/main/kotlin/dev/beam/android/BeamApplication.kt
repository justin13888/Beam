package dev.beam.android

import android.app.Application
import coil3.ImageLoader
import coil3.PlatformContext
import coil3.SingletonImageLoader
import dagger.hilt.android.HiltAndroidApp
import dev.beam.android.core.media.http.BeamImageLoader
import dev.beam.android.core.media.http.ServerCallFactory
import dev.beam.android.sync.ProgressFlusher
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch
import java.io.File
import javax.inject.Inject

/** The application. */
@HiltAndroidApp
public class BeamApplication :
    Application(),
    SingletonImageLoader.Factory {
    /**
     * Fetches under the session of whichever signed-in server the request's
     * origin matches -- not necessarily the active one -- and unauthenticated
     * from any other origin.
     *
     * Load-bearing rather than tidy: posters and backdrops are served from the
     * same authenticated origin as everything else, so an image loader without
     * the session cookie would get a 401 for every poster. It also applies that
     * server's trust decision, so artwork does not fail on exactly the
     * self-signed servers the trust prompt exists for.
     */
    @Inject
    internal lateinit var serverCalls: ServerCallFactory

    /** Sends positions recorded while offline, for as long as the process lives. */
    @Inject
    internal lateinit var progressFlusher: ProgressFlusher

    override fun onCreate() {
        super.onCreate()
        // Process-wide rather than tied to a screen: a reconnect while the app
        // sits in the background is as good a moment to drain as any.
        MainScope().launch { progressFlusher.run() }
    }

    /** Where the kernel counts this process's memory. A test points it elsewhere. */
    internal var statm: File = File("/proc/self/statm")

    /**
     * Withholds the background trim where it would abort the process
     * ([abortsWebView]).
     *
     * Every callback registered on the application is called from the super
     * method, WebView's among them, so not calling it is what keeps the trim
     * from WebView. It also keeps it from the image loader, which then holds
     * its decoded artwork until Android reclaims the process, and from Compose,
     * which holds its shadow cache until then or until the view drawing the
     * shadows leaves its window. Activities, services and content providers are
     * told by the framework directly.
     */
    override fun onTrimMemory(level: Int) {
        if (!abortsWebView(level, statm)) super.onTrimMemory(level)
    }

    override fun newImageLoader(context: PlatformContext): ImageLoader =
        BeamImageLoader.build(
            context = context,
            calls = serverCalls,
            diskCacheDirectory = cacheDir.resolve("artwork"),
        )
}

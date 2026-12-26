package dev.beam.android.e2e.store

import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.test.platform.app.InstrumentationRegistry
import coil3.EventListener
import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.annotation.DelicateCoilApi
import coil3.request.ErrorResult
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.request.crossfade
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

/**
 * Knows whether a poster is still on its way, which nothing on screen says:
 * artwork is decorative, so it has no semantics to wait on. Listens to the
 * app's own image loader, so what it waits for is what the app asked for.
 */
internal class ArtworkLoads {
    private val inFlight = AtomicInteger()
    private val failure = AtomicReference<Throwable?>()

    @OptIn(DelicateCoilApi::class)
    fun install() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val own: ImageLoader = SingletonImageLoader.get(context)
        SingletonImageLoader.setUnsafe(
            own
                .newBuilder()
                .crossfade(false)
                .eventListener(Listener())
                .build(),
        )
    }

    /** Wait until everything asked for is drawn; artwork that failed fails the run. */
    fun await(compose: ComposeTestRule) {
        compose.waitUntil("the artwork to load", TIMEOUT_MS) { inFlight.get() == 0 }
        failure.get()?.let { throw AssertionError("artwork did not load", it) }
    }

    private inner class Listener : EventListener() {
        override fun onStart(request: ImageRequest) {
            inFlight.incrementAndGet()
        }

        override fun onSuccess(
            request: ImageRequest,
            result: SuccessResult,
        ) {
            inFlight.decrementAndGet()
        }

        override fun onCancel(request: ImageRequest) {
            inFlight.decrementAndGet()
        }

        override fun onError(
            request: ImageRequest,
            result: ErrorResult,
        ) {
            failure.compareAndSet(null, result.throwable)
            inFlight.decrementAndGet()
        }
    }

    private companion object {
        const val TIMEOUT_MS = 60_000L
    }
}

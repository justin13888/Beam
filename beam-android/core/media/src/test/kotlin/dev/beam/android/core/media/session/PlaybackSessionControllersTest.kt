@file:UnstableApi

package dev.beam.android.core.media.session

import android.Manifest
import android.app.Application
import android.app.PendingIntent
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageInfo
import android.os.Process
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.MediaController
import androidx.media3.session.MediaSession
import androidx.media3.test.utils.TestExoPlayerBuilder
import androidx.media3.test.utils.robolectric.RobolectricUtil.runMainLooperUntil
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowBinder
import java.util.concurrent.ExecutionException

/**
 * Who may control playback: real controllers connecting to the session the
 * service publishes, each as the app it would come from. The session decides
 * from the caller's uid and package, so those are what each test sets.
 */
@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class PlaybackSessionControllersTest {
    private val context: Context = ApplicationProvider.getApplicationContext()
    private lateinit var player: ExoPlayer
    private lateinit var session: MediaSession

    @Before
    fun setUp() {
        player = TestExoPlayerBuilder(context).build()
        session =
            playbackSession(
                context,
                player,
                PendingIntent.getActivity(context, 0, Intent(), PendingIntent.FLAG_IMMUTABLE),
            )
    }

    @After
    fun tearDown() {
        ShadowBinder.reset()
        session.release()
        player.release()
    }

    @Test
    fun `the app itself can play and pause`() {
        val controller = connect(context, Process.myUid()).getOrThrow()

        assertTrue(controller.isCommandAvailable(Player.COMMAND_PLAY_PAUSE))
        controller.play()
        runMainLooperUntil { player.playWhenReady }
        controller.pause()
        runMainLooperUntil { !player.playWhenReady }
        controller.release()
    }

    /** What the lock screen, Bluetooth, Android Auto and Assistant hold. */
    @Test
    fun `a system controller can play and pause`() {
        val system = install("com.example.assistant", uid = 10_501, Manifest.permission.MEDIA_CONTENT_CONTROL)

        val controller = connect(system, uid = 10_501).getOrThrow()

        assertTrue(controller.isCommandAvailable(Player.COMMAND_PLAY_PAUSE))
        controller.release()
    }

    @Test
    fun `any other app is turned away`() {
        val other = install("com.example.other", uid = 10_502)

        val refusal = connect(other, uid = 10_502).exceptionOrNull()

        assertTrue("$refusal", refusal is ExecutionException && refusal.cause is SecurityException)
        assertFalse(player.playWhenReady)
        assertEquals(emptyList<String>(), session.connectedControllers.map { it.packageName })
    }

    /** Another app on the device, holding [permissions], seen as a caller. */
    private fun install(
        name: String,
        uid: Int,
        vararg permissions: String,
    ): Context {
        shadowOf(context.packageManager).installPackage(
            PackageInfo().apply {
                packageName = name
                applicationInfo =
                    ApplicationInfo().apply {
                        packageName = name
                        this.uid = uid
                    }
            },
        )
        shadowOf(context as Application).grantPermissions(CALLER_PID, uid, *permissions)
        return object : ContextWrapper(context) {
            override fun getPackageName(): String = name

            override fun getApplicationContext(): Context = this
        }
    }

    private fun connect(
        from: Context,
        uid: Int,
    ): Result<MediaController> {
        ShadowBinder.setCallingUid(uid)
        ShadowBinder.setCallingPid(if (uid == Process.myUid()) Process.myPid() else CALLER_PID)
        val connecting = MediaController.Builder(from, session.token).buildAsync()
        runMainLooperUntil { connecting.isDone }
        return runCatching { connecting.get() }
    }

    private companion object {
        const val CALLER_PID = 4242
    }
}

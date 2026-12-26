package dev.beam.android.e2e.store

import androidx.activity.ComponentActivity
import androidx.lifecycle.ViewModelProvider
import dev.beam.android.MainViewModel
import dev.beam.android.core.ffi.DeviceProfiles
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.e2e.E2eStack
import dev.beam.android.e2e.eventually
import dev.beam.android.e2e.shell
import kotlinx.coroutines.runBlocking

/** The device the listing is photographed on, set up through its shell user. */
internal object StoreDevice {
    fun resize(
        size: Size,
        density: Int? = null,
    ) {
        density?.let { shell("wm density $it") }
        shell("wm size ${size.width}x${size.height}")
        eventually("the display to be ${size.width}x${size.height}") {
            val reported = shell("wm size").lineSequence().last { it.isNotBlank() }
            true.takeIf { reported.endsWith("${size.width}x${size.height}") }
        }
        enterDemoMode()
    }

    /**
     * SystemUI's demo mode: a fixed clock, a full battery and Wi-Fi, and no
     * notifications, so no run's status bar differs from another's. Entered
     * again after a resize, which can rebuild the status bar.
     */
    fun enterDemoMode() {
        shell("settings put global sysui_demo_allowed 1")
        demo("enter")
        demo("clock -e hhmm 1000")
        demo("battery -e level 100 -e plugged false")
        demo("network -e wifi show -e level 4 -e fully true")
        demo("network -e mobile hide")
        demo("notifications -e visible false")
    }

    /** The device as it was found: it may be one a developer attached. */
    fun reset() {
        demo("exit")
        shell("settings delete global sysui_demo_allowed")
        shell("wm size reset")
        shell("wm density reset")
    }

    fun capture(
        form: FormFactor,
        shot: Shot,
    ) {
        val file = "${E2eStack.screensDir}/${form.fileFor(shot)}"
        shell("mkdir -p ${file.substringBeforeLast('/')}")
        shell("screencap -p $file")
    }

    /**
     * Report the device's decoders to the core as hardware ones.
     *
     * Every phone decodes H.264 in hardware and no emulator does, so without
     * this each title page would warn of stutter and battery drain that no
     * viewer of the listing would meet. Sent through the app's own repository,
     * as [MainViewModel] sends the real profile; Hilt offers a test no other
     * way to the running app's instance.
     */
    fun presentDecodersAsHardware(activity: ComponentActivity) {
        val viewModel = ViewModelProvider(activity)[MainViewModel::class.java]
        val playback =
            MainViewModel::class.java
                .getDeclaredField("playback")
                .apply { isAccessible = true }
                .get(viewModel) as PlaybackRepository
        val real = DeviceProfiles.build(activity, allowSoftwareDecode = false)
        runBlocking {
            playback.setDeviceProfile(
                real.copy(
                    videoDecoders = real.videoDecoders.map { it.copy(isHardwareAccelerated = true) },
                    audioDecoders = real.audioDecoders.map { it.copy(isHardwareAccelerated = true) },
                ),
            )
        }
    }

    private fun demo(command: String) {
        shell("am broadcast -a com.android.systemui.demo -e command $command")
    }
}

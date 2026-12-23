package dev.beam.android.core.ui

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext

/**
 * Android 17's runtime permission for reaching an address on the local
 * network -- a private, link-local or `.local` one, which is where a Beam
 * server usually is.
 *
 * Spelled out rather than read from `Manifest.permission`, where it exists
 * only from API 37: the constant is inlined either way, and the literal keeps
 * lint's InlinedApi check quiet on a name every API level accepts.
 */
public const val ACCESS_LOCAL_NETWORK: String = "android.permission.ACCESS_LOCAL_NETWORK"

/**
 * The first API level that keeps an app targeting it off the local network
 * without [ACCESS_LOCAL_NETWORK]. Below it the permission does not exist and
 * nothing is asked.
 */
public const val LOCAL_NETWORK_PERMISSION_API: Int = 37

/**
 * Asks for [ACCESS_LOCAL_NETWORK], where the device has it and the viewer
 * has not granted it, before a connection to a server.
 *
 * Which servers are local is not known before connecting -- a hostname may
 * resolve to either -- so every first connection asks, and connects whatever
 * the answer is: a server on a public address needs no permission, and must
 * still work when it is refused.
 */
public fun interface LocalNetworkAccess {
    /** Run [connect] once the viewer has answered, or at once if there is nothing to ask. */
    public fun beforeConnecting(connect: () -> Unit)
}

/** Whether connecting on a device at [sdkInt] would first have to ask. */
internal fun needsLocalNetworkRequest(
    context: Context,
    sdkInt: Int,
): Boolean =
    sdkInt >= LOCAL_NETWORK_PERMISSION_API &&
        context.checkSelfPermission(ACCESS_LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED

/**
 * The [LocalNetworkAccess] of the current screen, asking through the
 * activity's result registry.
 *
 * [sdkInt] is the device's level; a test names another, since Robolectric
 * cannot yet run API 37 itself.
 */
@Composable
public fun rememberLocalNetworkAccess(sdkInt: Int = Build.VERSION.SDK_INT): LocalNetworkAccess {
    val context = LocalContext.current
    // The connection waiting on the answer. Held in a plain field rather than
    // saved: MainActivity handles its configuration changes itself, so the
    // composition that asked is the one the answer comes back to.
    val pending = remember { PendingConnection() }
    val launcher =
        rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
            // The answer itself is not read: granted or refused, the viewer
            // asked to connect, and a public server is reachable either way.
            pending.take()?.invoke()
        }
    return remember(context, sdkInt, launcher, pending) {
        LocalNetworkAccess { connect ->
            if (needsLocalNetworkRequest(context, sdkInt)) {
                pending.connect = connect
                launcher.launch(ACCESS_LOCAL_NETWORK)
            } else {
                connect()
            }
        }
    }
}

/**
 * Shows [content] -- except, when the app opens already signed in to a
 * server on a device that has not granted [ACCESS_LOCAL_NETWORK], only once
 * the viewer has answered the request for it.
 *
 * That is an upgrade from a build that never asked: the stored session goes
 * straight to the home screen, whose first request would otherwise fail for
 * a local server before anything had asked. Whether to ask is settled once,
 * when [isReady] first holds; signing in later goes through sign-in's own
 * request, and is not asked about a second time here.
 *
 * The decision is per process, so a refusal is not remembered: the next cold
 * start while signed in asks again. That is deliberate. Android shows a
 * permission's prompt at most twice after refusals and answers every later
 * request as refused without showing anything, so the gate costs a viewer who
 * keeps refusing one more prompt, then nothing; and a refusal is no reason to
 * stop asking a viewer whose server may be local, where Beam cannot work
 * without the permission.
 */
@Composable
public fun LocalNetworkLaunchGate(
    isReady: Boolean,
    isSignedIn: Boolean,
    sdkInt: Int = Build.VERSION.SDK_INT,
    content: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val access = rememberLocalNetworkAccess(sdkInt)
    // Null until the stored session has been read. Saved, so a recreated
    // activity does not decide again once it has been answered; one recreated
    // while still waiting asks again, since the request it was waiting on
    // went with the old composition.
    var asking by rememberSaveable { mutableStateOf<Boolean?>(null) }
    val signedIn by rememberUpdatedState(isSignedIn)

    LaunchedEffect(isReady) {
        if (!isReady) return@LaunchedEffect
        if (asking == null) asking = signedIn && needsLocalNetworkRequest(context, sdkInt)
        if (asking == true) access.beforeConnecting { asking = false }
    }

    if (asking != true) content()
}

/** The one connection a request is answering for. */
private class PendingConnection {
    var connect: (() -> Unit)? = null

    fun take(): (() -> Unit)? = connect.also { connect = null }
}

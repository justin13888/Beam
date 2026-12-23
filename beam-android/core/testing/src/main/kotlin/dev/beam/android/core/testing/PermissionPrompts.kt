package dev.beam.android.core.testing

import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.result.ActivityResultRegistry
import androidx.activity.result.ActivityResultRegistryOwner
import androidx.activity.result.contract.ActivityResultContract
import androidx.activity.result.contract.ActivityResultContracts.RequestMultiplePermissions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.core.app.ActivityOptionsCompat
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows

/**
 * The system's runtime-permission prompt, standing in for the activity's own
 * result registry: it records every permission asked for, and answers each
 * as the viewer would have.
 *
 * The prompt is another app's window, which a Robolectric test cannot tap. A
 * granted answer also grants the permission to the application, as the
 * system does, so a second check reads it as held.
 */
public class PermissionPrompts(
    /** Whether the viewer allows what is asked for. */
    public var allow: Boolean = true,
) : ActivityResultRegistry() {
    private val mutableAsked = mutableListOf<String>()

    /** Every permission asked for, in order. */
    public val asked: List<String> get() = mutableAsked

    override fun <I, O> onLaunch(
        requestCode: Int,
        contract: ActivityResultContract<I, O>,
        input: I,
        options: ActivityOptionsCompat?,
    ) {
        val permission = input as String
        mutableAsked += permission
        if (allow) Shadows.shadowOf(RuntimeEnvironment.getApplication()).grantPermissions(permission)
        // Answered as the system answers, so the contract parses it exactly
        // as it parses the real prompt's result.
        val answer =
            Intent()
                .putExtra(RequestMultiplePermissions.EXTRA_PERMISSIONS, arrayOf(permission))
                .putExtra(
                    RequestMultiplePermissions.EXTRA_PERMISSION_GRANT_RESULTS,
                    intArrayOf(if (allow) PackageManager.PERMISSION_GRANTED else PackageManager.PERMISSION_DENIED),
                )
        dispatchResult(requestCode, contract.parseResult(Activity.RESULT_OK, answer))
    }
}

/** Compose [content] with [prompts] answering its permission requests. */
@Composable
public fun ProvidePermissionPrompts(
    prompts: PermissionPrompts,
    content: @Composable () -> Unit,
) {
    val owner =
        object : ActivityResultRegistryOwner {
            override val activityResultRegistry: ActivityResultRegistry = prompts
        }
    CompositionLocalProvider(LocalActivityResultRegistryOwner provides owner, content = content)
}

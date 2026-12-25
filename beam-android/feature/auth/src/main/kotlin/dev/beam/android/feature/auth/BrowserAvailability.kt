package dev.beam.android.feature.auth

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.webkit.WebView
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsService
import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.android.qualifiers.ApplicationContext
import dagger.hilt.components.SingletonComponent
import javax.inject.Inject

/**
 * Whether this device has a browser a person can sign in with.
 *
 * It decides which sign-in [AuthViewModel] opens with (ADR-0024): a phone signs
 * in in a browser and offers device sign-in as a second choice, while a device
 * without a usable browser goes straight to the code. An interface so each path
 * can be tested without a device of each kind.
 */
public fun interface BrowserAvailability {
    /** `true` when an in-app browser sign-in is something a person can use here. */
    public fun hasUsableBrowser(): Boolean

    /**
     * `true` when the device also has a browser of its own that can open over
     * the app. That one is preferred where the server allows it (ADR-0024):
     * unlike a WebView it offers the viewer's passkeys and saved passwords.
     */
    public fun hasSystemBrowser(): Boolean = false
}

/**
 * The platform's answer: no browser on a TV (`FEATURE_LEANBACK`), whose remote
 * makes a web form unusable even where a WebView exists, nor where no WebView
 * package is installed at all.
 */
internal class PlatformBrowserAvailability
    @Inject
    constructor(
        @ApplicationContext private val context: Context,
    ) : BrowserAvailability {
        override fun hasUsableBrowser(): Boolean =
            !context.packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK) &&
                WebView.getCurrentWebViewPackage() != null

        override fun hasSystemBrowser(): Boolean = context.customTabsBrowser() != null
    }

/**
 * The package of the browser that opens over the app: the viewer's default if
 * it supports Custom Tabs, otherwise another installed one that does.
 *
 * The installed ones have to be named: given none, `getPackageName` looks at
 * the default alone. They are visible because the manifest's `<queries>` asks
 * for them.
 */
internal fun Context.customTabsBrowser(): String? {
    val installed =
        packageManager
            .queryIntentServices(Intent(CustomTabsService.ACTION_CUSTOM_TABS_CONNECTION), 0)
            .map { it.serviceInfo.packageName }
    return CustomTabsClient.getPackageName(this, installed)
}

@Module
@InstallIn(SingletonComponent::class)
internal abstract class AuthModule {
    @Binds
    abstract fun browserAvailability(platform: PlatformBrowserAvailability): BrowserAvailability
}

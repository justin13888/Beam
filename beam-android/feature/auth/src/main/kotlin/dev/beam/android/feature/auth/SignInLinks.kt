package dev.beam.android.feature.auth

import android.content.Intent
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.getAndUpdate
import kotlinx.coroutines.flow.mapNotNull
import javax.inject.Inject
import javax.inject.Singleton

/**
 * The link the system browser opened the app with, between the activity that
 * receives it and the sign-in it belongs to.
 *
 * Any app can send one. Whether it means anything is the core's to say; this
 * only keeps it until the sign-in screen is there to ask.
 */
@Singleton
public class SignInLinks
    @Inject
    constructor() {
        private val waiting = MutableStateFlow<String?>(null)

        /** Each link, once. */
        internal val links: Flow<String> =
            waiting.filterNotNull().mapNotNull { waiting.getAndUpdate { null } }

        /**
         * Keep the link [intent] carries, if it carries one.
         *
         * Not one replayed from the recent apps list: that link was used when
         * it was new.
         */
        public fun offer(intent: Intent) {
            if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
            if (intent.action == Intent.ACTION_VIEW) intent.dataString?.let { waiting.value = it }
        }
    }

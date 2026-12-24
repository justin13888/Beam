package dev.beam.android.core.ui

import android.app.Activity
import androidx.activity.compose.LocalActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import dev.beam.android.core.ffi.tls.chooseClientCertificate
import java.net.URI

/**
 * Who the viewer is about to choose a client certificate for. A class rather
 * than a data class: asking twice about one host is two questions.
 */
public class ClientCertificateQuestion(
    public val host: String,
    public val port: Int,
    /** The alias to offer first, when one was chosen before. */
    public val current: String? = null,
) {
    public companion object {
        /** The question for the Beam server at [address], an origin or any URL on it. */
        public fun forServer(
            address: String,
            current: String?,
        ): ClientCertificateQuestion {
            // A `URL`, because `URI` has no host for a name with an underscore.
            val url = URI(address).toURL()
            return ClientCertificateQuestion(url.host, url.port.takeIf { it != -1 } ?: url.defaultPort, current)
        }
    }
}

/**
 * Open Android's certificate picker for as long as there is a [question], and
 * hand its answer to [onChosen]: an alias, or null when none was chosen.
 *
 * @param choose the picker, a parameter so that a test can answer for it.
 */
@Composable
public fun ClientCertificatePicker(
    question: ClientCertificateQuestion?,
    onChosen: (String?) -> Unit,
    choose: suspend (Activity, ClientCertificateQuestion) -> String? = { activity, asked ->
        chooseClientCertificate(activity, asked.host, asked.port, asked.current)
    },
) {
    val activity = LocalActivity.current ?: return
    val answer by rememberUpdatedState(onChosen)
    LaunchedEffect(question) {
        if (question != null) answer(choose(activity, question))
    }
}

package dev.beam.android.feature.auth

import android.webkit.ClientCertRequest
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.ffi.tls.DeviceCertificates
import dev.beam.android.core.ui.ClientCertificateQuestion
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.security.PrivateKey
import java.security.cert.X509Certificate
import javax.inject.Inject

/**
 * The client certificates the sign-in browser shows, and to whom.
 *
 * The server gets the certificate chosen for it, without another question.
 * Anyone else the flow passes through -- an identity provider behind the same
 * kind of ingress -- gets only what the viewer picks for them by name, and
 * that is remembered for this sign-in and no longer.
 *
 * A view model, because the picker is another activity and the answer has to
 * find its way back to the page that is waiting.
 */
@HiltViewModel
public class SignInCertificates
    @Inject
    constructor(
        private val device: DeviceCertificates,
    ) : ViewModel() {
        private val mutableQuestion = MutableStateFlow<ClientCertificateQuestion?>(null)

        /** Whom the viewer has to choose a certificate for before the page can go on. */
        public val question: StateFlow<ClientCertificateQuestion?> = mutableQuestion.asStateFlow()

        private var answer: CompletableDeferred<String?>? = null

        /** One question at a time; a page can open several connections at once. */
        private val asking = Mutex()

        private var server: Pair<String, Int>? = null
        private var serverAlias: String? = null
        private val elsewhere = mutableMapOf<Pair<String, Int>, String?>()

        /** The answers the page is still waiting for. */
        private val answering by lazy { SupervisorJob(viewModelScope.coroutineContext.job) }

        /** A sign-in at [url] is starting, to a server shown [alias]. Forgets what the last one was told. */
        internal fun begin(
            url: String,
            alias: String?,
        ) {
            val address = ClientCertificateQuestion.forServer(url, alias)
            server = canonical(address.host) to address.port
            serverAlias = alias
            elsewhere.clear()
        }

        /**
         * The browser is gone. What it still waited for is dropped rather than
         * answered, since the answer would go to a view that is destroyed, and
         * nobody is asked on its behalf any longer.
         */
        internal fun end() {
            answering.cancelChildren()
            answer = null
            mutableQuestion.value = null
        }

        /** The viewer's choice for [question], or null for none. */
        internal fun onChosen(alias: String?) {
            mutableQuestion.value = null
            answer?.complete(alias)
        }

        /** Someone the sign-in browser is connecting to asks for a certificate. */
        internal fun answer(request: ClientCertRequest) {
            viewModelScope.launch(answering) {
                val alias = aliasFor(canonical(request.host) to request.port)
                val identity = alias?.let { load(it) }
                if (identity == null) {
                    // Go on without one, as the browser does when nobody
                    // answers. A server that insists says so on its page.
                    request.ignore()
                } else {
                    request.proceed(identity.first, identity.second.toTypedArray())
                }
            }
        }

        private suspend fun aliasFor(peer: Pair<String, Int>): String? {
            if (peer == server) return serverAlias
            return asking.withLock {
                if (peer !in elsewhere) elsewhere[peer] = ask(peer)
                elsewhere[peer]
            }
        }

        private suspend fun ask(peer: Pair<String, Int>): String? {
            val waiting = CompletableDeferred<String?>()
            answer = waiting
            mutableQuestion.value = ClientCertificateQuestion(peer.first, peer.second)
            return waiting.await()
        }

        /** Off the main thread, where `KeyChain` throws. */
        private suspend fun load(alias: String): Pair<PrivateKey, List<X509Certificate>>? =
            withContext(Dispatchers.IO) {
                val key = device.privateKey(alias)
                val chain = device.chain(alias)
                if (key == null || chain == null) null else key to chain
            }

        private companion object {
            fun canonical(host: String): String =
                host
                    .removePrefix("[")
                    .removeSuffix("]")
                    .trimEnd('.')
                    .lowercase()
        }
    }

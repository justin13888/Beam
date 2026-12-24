package dev.beam.android.core.media.download

import uniffi.beam_client_core.KeyValueStore
import java.util.concurrent.ConcurrentHashMap

/**
 * Storage for a real core in these tests, held in memory.
 *
 * Scaffolding, never the subject: the core's download records are what the
 * tests here read, and the store's own behaviour is the shared contract's
 * concern (`KeyValueStoreContract` in `:core:ffi`).
 *
 * Creating one makes the core call back into this class's own copy of the
 * bindings. The native core is loaded once per JVM and keeps one set of
 * key-value store callbacks, the last registered; each class loader that loads
 * the bindings -- every Robolectric sandbox, and the plain JUnit tests' own --
 * registers its own as it does. Without this, a class run in another loader in
 * between leaves a core calling into handles that loader never issued, and
 * its calls never return (#588).
 */
internal class InMemoryKeyValueStore : KeyValueStore {
    private val plain = ConcurrentHashMap<String, String>()
    private val secret = ConcurrentHashMap<String, String>()

    init {
        registerCallbacks()
    }

    override suspend fun `get`(key: String): String? = plain[key]

    override suspend fun `put`(
        key: String,
        value: String,
    ) {
        plain[key] = value
    }

    override suspend fun `remove`(key: String) {
        plain.remove(key)
    }

    override suspend fun listKeys(prefix: String): List<String> = plain.keys.filter { it.startsWith(prefix) }

    override suspend fun getSecret(key: String): String? = secret[key]

    override suspend fun putSecret(
        key: String,
        value: String,
    ) {
        secret[key] = value
    }

    override suspend fun removeSecret(key: String) {
        secret.remove(key)
    }

    private companion object {
        /**
         * Repeats the registration the bindings make as they load, by
         * reflection because they keep it internal to `:core:ffi`. Bindings
         * that no longer have it fail every test that builds a core.
         */
        fun registerCallbacks() {
            val callbacks = Class.forName("uniffi.beam_client_core.uniffiCallbackInterfaceKeyValueStore")
            val library = Class.forName("uniffi.beam_client_core.UniffiLib")
            callbacks.declaredMethods
                // The compiler suffixes an internal function with its module's name.
                .single { it.name.substringBefore('$') == "register" }
                .invoke(callbacks.instance(), library.instance())
        }

        fun Class<*>.instance(): Any? = getField("INSTANCE").get(null)
    }
}

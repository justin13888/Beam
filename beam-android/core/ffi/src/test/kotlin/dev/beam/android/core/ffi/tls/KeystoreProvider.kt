package dev.beam.android.core.ffi.tls

import java.security.InvalidKeyException
import java.security.PrivateKey
import java.security.Provider
import java.security.PublicKey
import java.security.Signature
import java.security.SignatureSpi

/**
 * A key that signs only inside its keystore, as every key `KeyChain` answers
 * with does: nothing can be read out of it, and which signatures it makes is
 * found by asking. [refusal] is what asking for [algorithm] throws, or null
 * where it signs.
 */
internal class KeystoreKey(
    val held: PrivateKey,
    val refusal: (algorithm: String) -> Exception?,
) : PrivateKey {
    override fun getAlgorithm(): String = held.algorithm

    override fun getFormat(): String? = null

    override fun getEncoded(): ByteArray? = null
}

/** Signs with [KeystoreKey]s and no others, as the `AndroidKeyStore` provider does with its own. */
internal class KeystoreProvider : Provider(NAME, 1.0, "Signs with keys that cannot be exported") {
    init {
        ALGORITHMS.forEach { algorithm -> putService(KeystoreSignatures(this, algorithm)) }
    }

    companion object {
        const val NAME = "TestKeystore"

        private val ALGORITHMS =
            listOf("SHA256", "SHA384", "SHA512").flatMap { digest ->
                listOf("${digest}withRSA", "${digest}withRSA/PSS")
            }
    }
}

private class KeystoreSignatures(
    provider: Provider,
    algorithm: String,
) : Provider.Service(
        provider,
        "Signature",
        algorithm,
        KeystoreSignature::class.java.name,
        null,
        null,
    ) {
    override fun newInstance(constructorParameter: Any?): Any = KeystoreSignature(algorithm)

    override fun supportsParameter(parameter: Any?): Boolean = parameter is KeystoreKey
}

/**
 * Refuses when it is given the key, or not until it signs: a keystore does
 * either, the first as an [InvalidKeyException] and the second as a
 * `ProviderException`.
 */
private class KeystoreSignature(
    private val algorithm: String,
) : SignatureSpi() {
    private lateinit var signature: Signature
    private var refusal: Exception? = null

    override fun engineInitSign(privateKey: PrivateKey) {
        val key = privateKey as? KeystoreKey ?: throw InvalidKeyException("not a key of this keystore")
        refusal = key.refusal(algorithm)
        (refusal as? InvalidKeyException)?.let { throw it }
        signature = Signature.getInstance(algorithm).apply { initSign(key.held) }
    }

    override fun engineUpdate(byte: Byte) = signature.update(byte)

    override fun engineUpdate(
        bytes: ByteArray,
        offset: Int,
        length: Int,
    ) = signature.update(bytes, offset, length)

    override fun engineSign(): ByteArray {
        refusal?.let { throw it }
        return signature.sign()
    }

    override fun engineInitVerify(publicKey: PublicKey): Unit = throw InvalidKeyException("this keystore only signs")

    override fun engineVerify(signature: ByteArray): Boolean = throw UnsupportedOperationException()

    @Deprecated("Deprecated in Java")
    override fun engineSetParameter(
        parameter: String,
        value: Any?,
    ): Unit = throw UnsupportedOperationException()

    @Deprecated("Deprecated in Java")
    override fun engineGetParameter(parameter: String): Any = throw UnsupportedOperationException()
}

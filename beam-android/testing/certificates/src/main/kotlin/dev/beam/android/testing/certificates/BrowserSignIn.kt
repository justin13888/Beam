package dev.beam.android.testing.certificates

import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import java.util.regex.Pattern

/** The emulator's browser, which `scripts/android-e2e.sh` starts without its welcome screens. */
private const val CHROME = "com.android.chrome"
private val LOGIN = Pattern.compile("(?i)log ?in")

/**
 * From the app asking for a server to the end of the sign-in at [server],
 * which wants a client certificate: connect, choose the RSA one in Android's
 * picker, and sign in in the system browser (ADR-0024).
 *
 * The certificate is chosen twice, because the browser is another app: once for
 * Beam's own connection and once for Chrome's. The browser trusts the server's
 * private authority as Beam does, from Android's store.
 */
internal fun BeamScreen.signInToPrivateServer(server: String) {
    connect(server)
    pickCertificate(ClientKey.Rsa.alias)
    pickCertificate(ClientKey.Rsa.alias)
    // The page's own fields; the browser's address bar is one too.
    val page = By.pkg(CHROME).clazz("android.webkit.WebView")
    val fields = By.clazz("android.widget.EditText").hasAncestor(page)
    await(fields, "the identity provider's form in the system browser")
    capture("browser")
    val (email, password) = all(fields)
    email.text = "admin@beam.localhost"
    password.text = "password"
    await(chromeButton().text(LOGIN), "the form's button").click()
    // Beam's own page, on the server: no code exists until this is answered.
    await(By.pkg(CHROME).text("Sign in to the Beam app?"), "the server's confirmation page")
    capture("confirm")
    await(chromeButton().text("Continue"), "Continue").click()
}

/** A new selector each time, because naming its text changes it. */
private fun chromeButton(): BySelector = By.pkg(CHROME).clazz("android.widget.Button")

/** Give the app [server]'s address and connect to it. */
internal fun BeamScreen.connect(server: String) {
    await(By.pkg(APP).clazz("android.widget.EditText"), "the server address").text = server
    await(labelled("auth_connect"), "Connect").click()
}

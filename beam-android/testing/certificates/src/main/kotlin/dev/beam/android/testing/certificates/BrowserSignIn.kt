package dev.beam.android.testing.certificates

import androidx.test.uiautomator.By
import java.util.regex.Pattern

private val LOGIN = Pattern.compile("(?i)log ?in")

/**
 * From the app asking for a server to the end of the sign-in at [server],
 * which wants a client certificate: connect, choose the RSA one in Android's
 * picker, and fill in the identity provider's form in the app's own browser.
 */
internal fun BeamScreen.signInToPrivateServer(server: String) {
    connect(server)
    pickCertificate(ClientKey.Rsa.alias)
    // The page's own fields: the address field is one too, and is on
    // screen until the browser opens.
    val fields = By.clazz("android.widget.EditText").hasAncestor(By.pkg(APP).clazz("android.webkit.WebView"))
    await(fields, "the identity provider's form")
    capture("browser")
    val (email, password) = all(fields)
    email.text = "admin@beam.localhost"
    password.text = "password"
    await(By.pkg(APP).clazz("android.widget.Button").text(LOGIN), "the form's button").click()
}

/** Give the app [server]'s address and connect to it. */
internal fun BeamScreen.connect(server: String) {
    await(By.pkg(APP).clazz("android.widget.EditText"), "the server address").text = server
    await(labelled("auth_connect"), "Connect").click()
}

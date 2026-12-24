package dev.beam.android.testing.certificates

import android.os.Build
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import org.junit.After
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.util.regex.Pattern

/**
 * A server only its own people can reach (#562): its certificate and its
 * identity provider's are signed by a private authority, and it refuses the
 * handshake of anyone without a client certificate from that authority. Both
 * are installed in Android's store and nowhere in the app.
 *
 * One journey rather than several, because each step is only worth something
 * after the one before it: connect, pick the certificate, sign in in the
 * browser, see a poster, play, download, be killed and start again, lose the
 * certificate, and choose another.
 */
@RunWith(AndroidJUnit4::class)
class PrivateServerJourneyTest {
    private val certificates = CertificateStore()
    private val screen = BeamScreen()
    private val server =
        checkNotNull(InstrumentationRegistry.getArguments().getString("beamPrivateServer")) {
            "beamPrivateServer is not set; run the journey with `mise run android:e2e`"
        }

    /** The fixture title on this server; `scripts/android-e2e.sh` renders it. */
    private val poster: BySelector = By.pkg(APP).descContains("Beam Private Server")

    @Before
    fun setUp() {
        shell("pm clear $APP")
        // Asked about, and answered in the prompt, by the other journeys.
        if (Build.VERSION.SDK_INT >= LOCAL_NETWORK_API) shell("pm grant $APP android.permission.ACCESS_LOCAL_NETWORK")
        certificates.install()
    }

    @After
    fun tearDown() = certificates.clear()

    @Test
    fun aServerBehindAPrivateAuthorityAndAClientCertificate() {
        screen.restartApp()
        connect()
        signInInTheBrowser()

        screen.await(poster, "the server's title on Home")
        screen.awaitPicture(poster)
        screen.capture("home")

        allowSoftwareDecoding()
        play()
        download()

        // The choice outlives the process, and nothing is asked again.
        screen.restartApp()
        screen.await(poster, "the server's title after a restart")
        screen.capture("restarted")

        // Restarted, because a connection already open needs no certificate.
        certificates.remove(ClientKey.Rsa)
        screen.restartApp()
        screen.await(By.pkg(APP).textContains(unavailable()), "word that the certificate is gone")
        screen.capture("certificate-gone")
        chooseAnotherInSettings()
    }

    private fun connect() {
        screen.await(By.pkg(APP).clazz("android.widget.EditText"), "the server address").text = server
        screen.await(screen.labelled("auth_connect"), "Connect").click()
        screen.pickCertificate(ClientKey.Rsa.alias)
    }

    private fun signInInTheBrowser() {
        // The page's own fields: the address field is one too, and is on
        // screen until the browser opens.
        val fields = By.clazz("android.widget.EditText").hasAncestor(By.pkg(APP).clazz("android.webkit.WebView"))
        screen.await(fields, "the identity provider's form")
        screen.capture("browser")
        val (email, password) = screen.all(fields)
        email.text = "admin@beam.localhost"
        password.text = "password"
        screen.await(By.pkg(APP).clazz("android.widget.Button").text(LOGIN), "the form's button").click()
    }

    /** An emulator has no hardware decoder, so without it every title reads as unavailable. */
    private fun allowSoftwareDecoding() {
        screen.await(screen.labelled("nav_settings"), "Settings").click()
        screen.scrollTo(screen.labelled("settings_software_decode"), "software decoding").click()
        screen.await(screen.labelled("nav_home"), "Home").click()
    }

    private fun play() {
        screen.await(poster, "the title").click()
        screen.await(screen.labelled("detail_action_play"), "Play").click()
        val scrubber = screen.described("player_position")
        screen.await(scrubber, "the player")
        // The controls hide themselves once the picture is moving, and stay up otherwise.
        screen.awaitGone(scrubber, "the player's controls, so it is not playing:")
        screen.capture("playing")
        screen.back()
    }

    private fun download() {
        screen.await(screen.described("detail_download_for_offline"), "Download").click()
        screen.await(screen.labelled("nav_downloads"), "Downloads").click()
        screen.await(screen.labelled("downloads_section_downloaded"), "the finished download")
        screen.capture("downloaded")
    }

    private fun chooseAnotherInSettings() {
        screen.await(screen.labelled("nav_settings"), "Settings").click()
        // Without scrolling: it is beside the servers, where the message sends people.
        screen.await(By.pkg(APP).text(ClientKey.Rsa.alias), "the chosen certificate").click()
        screen.pickCertificate(ClientKey.Ec.alias)
        screen.await(By.pkg(APP).text(ClientKey.Ec.alias), "the new choice")
        screen.capture("chosen-again")
        screen.restartApp()
        screen.await(poster, "the server's title with the other certificate")
        screen.capture("home-again")
    }

    /** What the message says after the host it names. */
    private fun unavailable(): String =
        screen.string("error_client_certificate_unavailable").substringAfter("%1\$s").trim()

    private companion object {
        /** Android 17, which asks before an app may reach the local network (#552). */
        const val LOCAL_NETWORK_API = 37
        val LOGIN = Pattern.compile("(?i)log ?in")
    }
}

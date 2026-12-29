package dev.beam.android.navigation

import androidx.navigation3.runtime.NavKey
import dev.beam.android.core.model.PlaybackRequest
import kotlinx.serialization.Serializable

/**
 * Every place the app can be.
 *
 * Navigation 3 keys rather than string routes: the destination *is* the data,
 * so an argument cannot be spelled wrong, forgotten, or lost to URL encoding,
 * and the compiler checks that a navigation call carries what the screen needs.
 *
 * Serializable itself, so the compiler refuses a destination that cannot be
 * written into saved state, and the sealed serializer's descriptor lists
 * every destination for the test that round-trips them.
 */
@Serializable
public sealed interface Destination : NavKey

/** The top-level tabs, which the navigation bar and rail render. */
@Serializable
public enum class TopLevel : Destination {
    /** Continue watching and the curated rows. */
    Home,

    /** Every library on the server. */
    Libraries,

    /** The whole catalog, filtered and searched. */
    Explore,

    /** Offline downloads. */
    Downloads,

    /** Preferences, the account, and this device's trust decisions. */
    Settings,
}

/** One title's page. */
@Serializable
public data class MediaDetail(
    val mediaId: String,
) : Destination

/** Every collection the viewer's films are in. */
@Serializable
public data object Collections : Destination

/** One collection's films. */
@Serializable
public data class CollectionDetail(
    val collectionId: String,
) : Destination

/** The people the viewer's titles credit, and the search for them. */
@Serializable
public data object People : Destination

/** One person's page. */
@Serializable
public data class PersonDetail(
    val personId: String,
) : Destination

/** One library's contents. */
@Serializable
public data class LibraryDetail(
    val libraryId: String,
) : Destination

/** Watch history. */
@Serializable
public data object History : Destination

/** The administrative area. */
@Serializable
public data object Admin : Destination

/**
 * Fullscreen playback.
 *
 * Its own destination rather than an overlay, which is what makes rotation,
 * picture-in-picture and the back stack behave: the player is a place the
 * viewer navigated to, and the system treats it as one.
 */
@Serializable
public data class Player(
    val fileId: String,
    val mediaId: String? = null,
    val episodeId: String? = null,
    val title: String = "",
    val startPositionSecs: Double = 0.0,
    /** Whether the viewer chose this file by hand; see [dev.beam.android.core.model.PlaybackRequest.isSourcePicked]. */
    val isSourcePicked: Boolean = false,
) : Destination {
    public companion object {
        /**
         * The destination that plays [request], keeping where it starts
         * (issue #466) and whether its file was picked by hand.
         */
        public fun of(request: PlaybackRequest): Player =
            Player(
                fileId = request.fileId,
                mediaId = request.mediaId,
                episodeId = request.episodeId,
                title = request.title,
                startPositionSecs = request.startPositionSecs,
                isSourcePicked = request.isSourcePicked,
            )
    }
}

/** Sign-in, shown when there is no session. */
@Serializable
public data object SignIn : Destination

/**
 * The tab whose list this destination is the detail of, or null where it
 * takes the whole window.
 *
 * On a wide window the detail is laid beside its list rather than over it
 * (#533): a library's contents beside the libraries, and watch history or the
 * administrative area beside settings. A title's page, a person's, a
 * collection's and the player are not details of a list -- each is a place of
 * its own, shown alone.
 */
public val Destination.detailOf: TopLevel?
    get() =
        when (this) {
            is LibraryDetail -> TopLevel.Libraries
            History, Admin -> TopLevel.Settings
            is TopLevel, is MediaDetail, is CollectionDetail, is PersonDetail, is Player -> null
            Collections, People, SignIn -> null
        }

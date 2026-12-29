package dev.beam.android.ui

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Home
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.VideoLibrary
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.adaptive.ExperimentalMaterial3AdaptiveApi
import androidx.compose.material3.adaptive.navigation.BackNavigationBehavior
import androidx.compose.material3.adaptive.navigation3.ListDetailSceneStrategy
import androidx.compose.material3.adaptive.navigation3.rememberListDetailSceneStrategy
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.DEFAULT_ARGS_KEY
import androidx.lifecycle.HasDefaultViewModelProviderFactory
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewmodel.CreationExtras
import androidx.lifecycle.viewmodel.MutableCreationExtras
import androidx.lifecycle.viewmodel.compose.LocalViewModelStoreOwner
import androidx.lifecycle.viewmodel.navigation3.rememberViewModelStoreNavEntryDecorator
import androidx.navigation3.runtime.NavBackStack
import androidx.navigation3.runtime.NavEntry
import androidx.navigation3.runtime.NavEntryDecorator
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.runtime.entryProvider
import androidx.navigation3.runtime.rememberNavBackStack
import androidx.navigation3.runtime.rememberSaveableStateHolderNavEntryDecorator
import androidx.navigation3.ui.NavDisplay
import androidx.savedstate.serialization.encodeToSavedState
import dev.beam.android.MainViewModel
import dev.beam.android.R
import dev.beam.android.core.designsystem.BeamSizes
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.LocalIsTelevision
import dev.beam.android.core.designsystem.TelevisionOverscan
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.ui.KeepRemotePlace
import dev.beam.android.core.ui.ProvideListInsets
import dev.beam.android.feature.admin.AdminRoute
import dev.beam.android.feature.auth.AuthRoute
import dev.beam.android.feature.detail.CollectionRoute
import dev.beam.android.feature.detail.DetailRoute
import dev.beam.android.feature.detail.PersonRoute
import dev.beam.android.feature.downloads.DownloadsRoute
import dev.beam.android.feature.explore.CatalogLinks
import dev.beam.android.feature.explore.CollectionsRoute
import dev.beam.android.feature.explore.ExploreRoute
import dev.beam.android.feature.explore.PeopleRoute
import dev.beam.android.feature.history.HistoryRoute
import dev.beam.android.feature.home.HomeRoute
import dev.beam.android.feature.libraries.LibrariesRoute
import dev.beam.android.feature.libraries.LibraryDetailPlaceholder
import dev.beam.android.feature.player.PlayerRoute
import dev.beam.android.feature.settings.SettingsRoute
import dev.beam.android.navigation.Admin
import dev.beam.android.navigation.CollectionDetail
import dev.beam.android.navigation.Collections
import dev.beam.android.navigation.Destination
import dev.beam.android.navigation.History
import dev.beam.android.navigation.LibraryDetail
import dev.beam.android.navigation.MediaDetail
import dev.beam.android.navigation.People
import dev.beam.android.navigation.PersonDetail
import dev.beam.android.navigation.Player
import dev.beam.android.navigation.SignIn
import dev.beam.android.navigation.TopLevel
import dev.beam.android.navigation.detailOf
import kotlinx.serialization.KSerializer

/**
 * The whole app: one back stack, rendered by [NavDisplay].
 *
 * Navigation 3 makes the back stack ordinary observable state, which is what
 * lets the tab bar, the detail pane and the player share one history rather
 * than each keeping its own and disagreeing about what "back" means.
 *
 * Compose it only once the stored session has been read: [isSignedIn] picks
 * the start destination in the first composition and is not read for it again.
 *
 * [isSignedIn], [isAdmin] and [isSessionExpired] are about the viewer's own
 * server, whether or not the demo (#615) is shown. The demo opens on home with
 * everything available, stays marked, and leaves for the connect screen.
 */
@Composable
public fun BeamApp(
    isSignedIn: Boolean,
    isAdmin: Boolean,
    isSessionExpired: Boolean,
    modifier: Modifier = Modifier,
    viewModel: MainViewModel = hiltViewModel(),
) {
    // Held here so that it changes together with the back stack: the screens
    // of one side are never composed over the other's data. Only this shell
    // turns the demo on or off.
    var isDemo by remember { mutableStateOf(viewModel.isDemo.value) }
    val backStack = rememberNavBackStack(if (isSignedIn || isDemo) TopLevel.Home else SignIn)
    var selectedTab by rememberSaveable { mutableStateOf(TopLevel.Home) }

    // The start destination is chosen once, so a session the server refuses
    // mid-use has to move the viewer explicitly. Everything on the stack was
    // reached with the refused session, so it goes rather than sitting under
    // sign-in for back to return to.
    LaunchedEffect(isSessionExpired, isDemo) {
        if (isSessionExpired && !isDemo && backStack.lastOrNull() !is SignIn) {
            backStack.clear()
            backStack.add(SignIn)
        }
    }

    val enterDemo = {
        viewModel.enterDemo()
        isDemo = true
        backStack.clear()
        backStack.add(TopLevel.Home)
        selectedTab = TopLevel.Home
    }
    // To the connect screen, with home under it for a viewer who was signed in
    // all along, so that back takes them to their own server.
    val leaveDemo = {
        viewModel.leaveDemo()
        isDemo = false
        backStack.clear()
        if (isSignedIn) backStack.add(TopLevel.Home)
        backStack.add(SignIn)
        selectedTab = TopLevel.Home
    }
    val demo = DemoControls(isDemo, enter = enterDemo, leave = leaveDemo)
    val canAdminister = isAdmin || isDemo

    // The player and sign-in take the whole screen: a navigation bar over a
    // film, or beside a sign-in form, is chrome for a place the viewer cannot
    // currently go.
    val current = backStack.lastOrNull()
    val isImmersive = current is Player || current is SignIn

    val openTab: (TopLevel) -> Unit = { destination ->
        selectedTab = destination
        // Switching tabs resets to that tab's root rather than pushing on top
        // of the current stack, which is what stops the back button walking
        // backwards through every tab the viewer has ever touched.
        backStack.clear()
        backStack.add(destination)
    }

    if (LocalIsTelevision.current) {
        TelevisionShell(
            isImmersive = isImmersive,
            selectedTab = selectedTab,
            onSelectTab = openTab,
            modifier = modifier,
            banner = { if (isDemo) DemoBar(onLeave = leaveDemo) },
        ) { contentModifier ->
            BeamNavDisplay(backStack, demo, canAdminister, contentModifier) { selectedTab = it }
        }
        return
    }

    if (isImmersive) {
        // Without the scaffold's own surface nothing sets a background or a
        // content colour, and sign-in was black text on the launch theme's
        // near-black window.
        Surface(modifier.fillMaxSize()) {
            BeamNavDisplay(backStack, demo, canAdminister, Modifier.fillMaxSize()) { selectedTab = it }
        }
        return
    }

    NavigationSuiteScaffold(
        modifier = modifier,
        navigationSuiteItems = {
            TopLevel.entries.forEach { destination ->
                item(
                    selected = selectedTab == destination,
                    onClick = { openTab(destination) },
                    icon = { Icon(destination.icon(), contentDescription = null) },
                    label = { Text(stringResource(destination.label())) },
                )
            }
        },
    ) {
        // Clear of the status bar and any cutout, once for every screen here:
        // none has an app bar of its own to do it (#573). Not the bottom: the
        // navigation bar already stands there or, beside a rail, a list runs to
        // the window's edge and only its last row is brought clear (#579).
        val insets = WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)
        Column(Modifier.fillMaxSize().windowInsetsPadding(insets)) {
            if (isDemo) DemoBar(onLeave = leaveDemo)
            ProvideListInsets { measured ->
                BeamNavDisplay(
                    backStack,
                    demo,
                    canAdminister,
                    Modifier.fillMaxSize().then(measured),
                ) { selectedTab = it }
            }
        }
    }
}

/** Has a television's remote come back to where it was in each entry. */
private fun keepRemotePlaceDecorator(): NavEntryDecorator<NavKey> =
    NavEntryDecorator(decorate = { entry: NavEntry<NavKey> -> KeepRemotePlace { entry.Content() } })

/** Where a television lays sign-in out: clear of the screen's edge, and no wider than a form reads well at. */
private val TelevisionForm: Modifier =
    Modifier
        .windowInsetsPadding(TelevisionOverscan)
        .wrapContentWidth()
        .widthIn(max = BeamSizes.TelevisionFormMaxWidth)

/** Whether the demo is shown, and the ways into and out of it. */
private class DemoControls(
    val isActive: Boolean,
    val enter: () -> Unit,
    val leave: () -> Unit,
) {
    /**
     * What an entry's view models and saved state are kept under. The demo's
     * are its own: home there and home on the viewer's server are the same
     * destination, and one must never open with what the other loaded.
     */
    fun contentKey(destination: NavKey): Any = if (isActive) "demo:$destination" else destination.toString()
}

/** Says this is the demo on every screen but the player, with the way out of it. */
@Composable
private fun DemoBar(onLeave: () -> Unit) {
    Surface(color = MaterialTheme.colorScheme.tertiaryContainer) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(start = BeamSpacing.Medium, end = BeamSpacing.Small),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
        ) {
            Text(
                text = stringResource(R.string.demo_bar_label),
                style = MaterialTheme.typography.labelLarge,
                modifier = Modifier.weight(1f),
            )
            TextButton(
                onClick = onLeave,
                colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.onTertiaryContainer),
            ) {
                Text(stringResource(R.string.demo_bar_leave))
            }
        }
    }
}

@OptIn(ExperimentalMaterial3AdaptiveApi::class)
@Composable
private fun BeamNavDisplay(
    backStack: NavBackStack<NavKey>,
    demo: DemoControls,
    isAdmin: Boolean,
    modifier: Modifier = Modifier,
    onSelectTab: (TopLevel) -> Unit,
) {
    // On a wide window a list and the detail opened from it share the window
    // (#533); on a compact one the strategy declines and each entry has the
    // window to itself, as before. Both are laid out from the one back stack,
    // so resizing or folding the device mid-way re-lays the same history
    // rather than losing the side that no longer fits: back from a detail is
    // its list whichever way it was shown. Never on a television, whose window
    // is as wide but is read from across a room: there each has all of it.
    //
    // Back pops until what is on screen changes, not until the scaffold's
    // layout does. Under the default -- pop until the layout changes -- back
    // from a library or from watch history walked straight past the list and
    // out of the app on a wide window, as BeamAppListDetailTest shows.
    val listDetail =
        rememberListDetailSceneStrategy<NavKey>(backNavigationBehavior = BackNavigationBehavior.PopUntilContentChange)

    NavDisplay(
        backStack = backStack,
        modifier = modifier,
        onBack = { backStack.removeLastOrNull() },
        sceneStrategies = if (LocalIsTelevision.current) emptyList() else listOf(listDetail),
        entryDecorators =
            listOf(
                rememberSaveableStateHolderNavEntryDecorator(),
                // Without this a view model is rebuilt on every recomposition of
                // its entry, which for a screen holding a paged list means
                // refetching page one every time the viewer rotates the device.
                rememberViewModelStoreNavEntryDecorator(),
                // Inside the first, which keeps it while the entry is on the stack.
                remember { keepRemotePlaceDecorator() },
            ),
        entryProvider =
            entryProvider {
                entry<TopLevel>(clazzContentKey = demo::contentKey, metadata = { it.paneMetadata() }) { destination ->
                    when (destination) {
                        TopLevel.Home -> {
                            HomeRoute(
                                onOpenMedia = { backStack.add(MediaDetail(it)) },
                                onResume = { entry ->
                                    backStack.add(
                                        Player(
                                            fileId = entry.fileId,
                                            mediaId = entry.media?.id,
                                            episodeId = entry.episode?.id,
                                            title = entry.media?.title.orEmpty(),
                                            startPositionSecs = entry.positionSecs,
                                        ),
                                    )
                                },
                            )
                        }

                        TopLevel.Libraries -> {
                            LibrariesRoute(
                                onOpenLibrary = { backStack.showDetail(LibraryDetail(it)) },
                            )
                        }

                        TopLevel.Explore -> {
                            ExploreRoute(
                                onOpenMedia = { backStack.add(MediaDetail(it)) },
                                links =
                                    CatalogLinks(
                                        onOpenCollections = { backStack.add(Collections) },
                                        onOpenPeople = { backStack.add(People) },
                                    ),
                            )
                        }

                        TopLevel.Downloads -> {
                            DownloadsRoute(
                                onPlay = { request -> backStack.add(Player.of(request)) },
                            )
                        }

                        TopLevel.Settings -> {
                            SettingsRoute(
                                // Signing out of the demo is leaving it.
                                onSignedOut = {
                                    if (demo.isActive) {
                                        demo.leave()
                                    } else {
                                        backStack.clear()
                                        backStack.add(SignIn)
                                    }
                                },
                                onOpenHistory = { backStack.showDetail(History) },
                                onOpenAdmin = { backStack.showDetail(Admin) },
                                // Everything on the back stack came from the
                                // server just left, so the app starts afresh
                                // at home against the new one.
                                onServerSwitched = {
                                    backStack.clear()
                                    backStack.add(TopLevel.Home)
                                    onSelectTab(TopLevel.Home)
                                },
                                // On top of settings, so backing out of adding
                                // a server returns here. The demo's own server
                                // is the only one it has.
                                onAddServer = { if (demo.isActive) demo.leave() else backStack.add(SignIn) },
                            )
                        }
                    }
                }

                entry<MediaDetail>(clazzContentKey = demo::contentKey) {
                    ProvideArguments(it, MediaDetail.serializer()) {
                        DetailRoute(
                            onPlay = { request -> backStack.add(Player.of(request)) },
                            onOpenPerson = { person -> backStack.add(PersonDetail(person)) },
                            onOpenCollection = { collection -> backStack.add(CollectionDetail(collection)) },
                        )
                    }
                }

                entry<Collections>(clazzContentKey = demo::contentKey) {
                    CollectionsRoute(onOpenCollection = { backStack.add(CollectionDetail(it)) })
                }

                entry<CollectionDetail>(clazzContentKey = demo::contentKey) {
                    ProvideArguments(it, CollectionDetail.serializer()) {
                        CollectionRoute(onOpenMedia = { mediaId -> backStack.add(MediaDetail(mediaId)) })
                    }
                }

                entry<People>(clazzContentKey = demo::contentKey) {
                    PeopleRoute(onOpenPerson = { backStack.add(PersonDetail(it)) })
                }

                entry<PersonDetail>(clazzContentKey = demo::contentKey) {
                    ProvideArguments(it, PersonDetail.serializer()) {
                        PersonRoute(onOpenMedia = { mediaId -> backStack.add(MediaDetail(mediaId)) })
                    }
                }

                entry<LibraryDetail>(clazzContentKey = demo::contentKey, metadata = { it.paneMetadata() }) {
                    // The library's contents are the catalog filtered to it, so
                    // the explore screen renders them rather than a near-duplicate
                    // screen existing solely to show a different query. Its view
                    // model reads `libraryId` from the arguments provided here.
                    ProvideArguments(it, LibraryDetail.serializer()) {
                        ExploreRoute(onOpenMedia = { mediaId -> backStack.add(MediaDetail(mediaId)) })
                    }
                }

                entry<History>(clazzContentKey = demo::contentKey, metadata = { it.paneMetadata() }) {
                    HistoryRoute(onOpenMedia = { backStack.add(MediaDetail(it)) })
                }

                entry<Admin>(clazzContentKey = demo::contentKey, metadata = { it.paneMetadata() }) {
                    if (isAdmin) AdminRoute() else Box(Modifier.fillMaxSize())
                }

                entry<Player>(clazzContentKey = demo::contentKey) { destination ->
                    ProvideArguments(destination, Player.serializer()) {
                        PlayerRoute(
                            request =
                                PlaybackRequest(
                                    mediaId = destination.mediaId.orEmpty(),
                                    episodeId = destination.episodeId,
                                    fileId = destination.fileId,
                                    title = destination.title,
                                    startPositionSecs = destination.startPositionSecs,
                                    isSourcePicked = destination.isSourcePicked,
                                ),
                            onClose = { backStack.removeLastOrNull() },
                        )
                    }
                }

                entry<SignIn>(clazzContentKey = demo::contentKey) {
                    AuthRoute(
                        onSignedIn = {
                            backStack.clear()
                            backStack.add(TopLevel.Home)
                            onSelectTab(TopLevel.Home)
                        },
                        onTryDemo = demo.enter,
                        // Here rather than around the display, which it shares
                        // with the player: that one stays edge to edge.
                        modifier = if (LocalIsTelevision.current) TelevisionForm else Modifier.safeDrawingPadding(),
                    )
                }
            },
    )
}

/**
 * Where [this] sits in a list-detail layout: the list pane of its tab's scene,
 * the detail pane of the tab it is a [detailOf], or nowhere -- shown alone.
 *
 * Each tab is its own scene, keyed by the tab, so a detail is only ever laid
 * beside the list it was opened from.
 */
@OptIn(ExperimentalMaterial3AdaptiveApi::class)
private fun Destination.paneMetadata(): Map<String, Any> {
    val listOf = detailOf
    return when {
        listOf != null -> {
            ListDetailSceneStrategy.detailPane(sceneKey = listOf)
        }

        // The libraries say what their detail pane is for until one is opened.
        // Settings has no placeholder: its list is the screen, and opening
        // nothing beside it leaves it the whole window.
        this == TopLevel.Libraries -> {
            ListDetailSceneStrategy.listPane(sceneKey = this, detailPlaceholder = { LibraryDetailPlaceholder() })
        }

        this == TopLevel.Settings -> {
            ListDetailSceneStrategy.listPane(sceneKey = this)
        }

        else -> {
            emptyMap()
        }
    }
}

/**
 * Opens [detail], in place of any detail of the same list already open.
 *
 * Choosing a second library while the first is shown beside the list switches
 * the pane to it, rather than stacking one detail on another for back to walk
 * through. On a compact window the list is the top of the stack when it is
 * tapped, so there is nothing to replace and this is a plain push.
 */
private fun NavBackStack<NavKey>.showDetail(detail: Destination) {
    val list = checkNotNull(detail.detailOf) { "$detail is not the detail of a list" }
    while ((lastOrNull() as? Destination)?.detailOf == list) removeLastOrNull()
    add(detail)
}

/**
 * Hands [destination]'s fields to the view models created under [content], as
 * the defaults of their `SavedStateHandle`.
 *
 * The detail and player view models read their arguments -- `mediaId`,
 * `fileId` -- from the handle, and Navigation 3 puts nothing there: its
 * per-entry store owner has no idea what the key holds. Without this, opening
 * either screen throws in the view model's constructor. The key is encoded by
 * its own serializer, so each field lands under its property name and a field
 * added to a destination reaches its view model with no second list to keep.
 */
@Composable
private fun <T : Any> ProvideArguments(
    destination: T,
    serializer: KSerializer<T>,
    content: @Composable () -> Unit,
) {
    val owner = checkNotNull(LocalViewModelStoreOwner.current) { "an entry always has a store owner" }
    val withArguments =
        remember(owner, destination) {
            // The entry decorator's owner always carries the saved-state
            // extras a handle is built from; only the arguments are missing.
            val defaults =
                checkNotNull(owner as? HasDefaultViewModelProviderFactory) {
                    "an entry's store owner supplies the default factory"
                }
            val arguments = encodeToSavedState(serializer, destination)
            object : ViewModelStoreOwner by owner, HasDefaultViewModelProviderFactory {
                override val defaultViewModelProviderFactory: ViewModelProvider.Factory =
                    defaults.defaultViewModelProviderFactory

                override val defaultViewModelCreationExtras: CreationExtras =
                    MutableCreationExtras(defaults.defaultViewModelCreationExtras).apply {
                        set(DEFAULT_ARGS_KEY, arguments)
                    }
            }
        }
    CompositionLocalProvider(LocalViewModelStoreOwner provides withArguments, content = content)
}

@StringRes
internal fun TopLevel.label(): Int =
    when (this) {
        TopLevel.Home -> R.string.nav_home
        TopLevel.Libraries -> R.string.nav_libraries
        TopLevel.Explore -> R.string.nav_explore
        TopLevel.Downloads -> R.string.nav_downloads
        TopLevel.Settings -> R.string.nav_settings
    }

internal fun TopLevel.icon(): ImageVector =
    when (this) {
        TopLevel.Home -> Icons.Rounded.Home
        TopLevel.Libraries -> Icons.Rounded.VideoLibrary
        TopLevel.Explore -> Icons.Rounded.Search
        TopLevel.Downloads -> Icons.Rounded.Download
        TopLevel.Settings -> Icons.Rounded.Settings
    }

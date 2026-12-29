package dev.beam.android.feature.settings

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Logout
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.designsystem.BeamTextStyles
import dev.beam.android.core.designsystem.LocalIsTelevision
import dev.beam.android.core.designsystem.component.SectionHeader
import dev.beam.android.core.designsystem.supportsDynamicColor
import dev.beam.android.core.model.PaletteSource
import dev.beam.android.core.model.QualityPreference
import dev.beam.android.core.model.SkipPreferences
import dev.beam.android.core.model.ThemeMode
import dev.beam.android.core.ui.ClientCertificatePicker
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.joinMetadata
import dev.beam.android.core.ui.listContentPadding
import dev.beam.android.core.ui.rememberEntryFocus
import dev.beam.android.core.ui.remotePlace
import uniffi.beam_client_core.LanguagePreferences
import uniffi.beam_client_core.ServerSummary
import uniffi.beam_client_core.SessionState
import java.text.DateFormat
import java.util.Date

/** Settings, wired to its view model. */
@Composable
public fun SettingsRoute(
    onSignedOut: () -> Unit,
    onOpenHistory: () -> Unit,
    onOpenAdmin: () -> Unit,
    modifier: Modifier = Modifier,
    onServerSwitched: () -> Unit = {},
    onAddServer: () -> Unit = {},
    viewModel: SettingsViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()

    LaunchedEffect(state.isSignedOut) {
        if (state.isSignedOut) onSignedOut()
    }

    ClientCertificatePicker(state.clientCertificateQuestion, viewModel::onClientCertificateChosen)

    LaunchedEffect(state.hasSwitchedServer) {
        if (state.hasSwitchedServer) onServerSwitched()
    }

    SettingsScreen(
        state = state,
        appVersion = installedVersion(),
        onOpenHistory = onOpenHistory,
        onOpenAdmin = onOpenAdmin,
        onSwitchServer = viewModel::switchServer,
        onRemoveServer = viewModel::removeServer,
        onAddServer = onAddServer,
        onThemeMode = viewModel::setThemeMode,
        onPaletteSource = viewModel::setPaletteSource,
        onQuality = viewModel::setQuality,
        onAutoPlayNext = viewModel::setAutoPlayNext,
        onAllowSoftwareDecode = viewModel::setAllowSoftwareDecode,
        onDownloadOverCellular = viewModel::setDownloadOverCellular,
        onRevokeSession = viewModel::revokeSession,
        onForgetCertificates = viewModel::forgetCertificates,
        onSignOut = viewModel::signOut,
        onSignOutEverywhere = viewModel::signOutEverywhere,
        onDismissError = viewModel::clearError,
        onLanguagePreferences = viewModel::setLanguagePreferences,
        onChooseClientCertificate = viewModel::chooseClientCertificate,
        onForgetClientCertificate = viewModel::forgetClientCertificate,
        onSkips = viewModel::setSkips,
        modifier = modifier,
    )
}

/** Settings, as a function of its state. */
@Composable
internal fun SettingsScreen(
    state: SettingsUiState,
    appVersion: String,
    onOpenHistory: () -> Unit,
    onOpenAdmin: () -> Unit,
    onThemeMode: (ThemeMode) -> Unit,
    onPaletteSource: (PaletteSource) -> Unit,
    onQuality: (QualityPreference) -> Unit,
    onAutoPlayNext: (Boolean) -> Unit,
    onAllowSoftwareDecode: (Boolean) -> Unit,
    onDownloadOverCellular: (Boolean) -> Unit,
    onRevokeSession: (String) -> Unit,
    onForgetCertificates: () -> Unit,
    onSignOut: () -> Unit,
    onSignOutEverywhere: () -> Unit,
    modifier: Modifier = Modifier,
    onSwitchServer: (String) -> Unit = {},
    onRemoveServer: (String) -> Unit = {},
    onAddServer: () -> Unit = {},
    onDismissError: () -> Unit = {},
    onLanguagePreferences: (LanguagePreferences) -> Unit = {},
    onChooseClientCertificate: () -> Unit = {},
    onForgetClientCertificate: () -> Unit = {},
    onSkips: (SkipPreferences) -> Unit = {},
) {
    var confirmingSignOutEverywhere by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf<ServerSummary?>(null) }

    removing?.let { server ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text(stringResource(R.string.settings_forget_server_title, server.displayName)) },
            text = {
                Text(stringResource(R.string.settings_forget_server_body))
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        removing = null
                        onRemoveServer(server.id)
                    },
                ) { Text(stringResource(R.string.settings_forget)) }
            },
            dismissButton = {
                TextButton(
                    onClick = { removing = null },
                ) { Text(stringResource(R.string.settings_cancel)) }
            },
        )
    }
    val preferences = state.preferences

    if (confirmingSignOutEverywhere) {
        AlertDialog(
            onDismissRequest = { confirmingSignOutEverywhere = false },
            title = { Text(stringResource(R.string.settings_sign_out_everywhere_title)) },
            text = {
                Text(stringResource(R.string.settings_sign_out_everywhere_body))
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirmingSignOutEverywhere = false
                        onSignOutEverywhere()
                    },
                ) { Text(stringResource(R.string.settings_sign_out_everywhere)) }
            },
            dismissButton = {
                TextButton(
                    onClick = { confirmingSignOutEverywhere = false },
                ) { Text(stringResource(R.string.settings_cancel)) }
            },
        )
    }

    state.error?.let { error ->
        AlertDialog(
            onDismissRequest = onDismissError,
            title = { Text(stringResource(R.string.settings_error_title)) },
            text = { Text(error.asString()) },
            confirmButton = { TextButton(onClick = onDismissError) { Text(stringResource(R.string.settings_ok)) } },
        )
    }

    // The remote starts on the server in use, not on the sign-out button above
    // it, where a press too many would sign the viewer out.
    val activeServer = remember { FocusRequester() }
    val isTelevision = LocalIsTelevision.current

    LazyColumn(
        modifier = modifier.fillMaxSize().entryFocus(rememberEntryFocus(), fallback = activeServer),
        contentPadding = listContentPadding(PaddingValues(bottom = BeamSpacing.ExtraLarge)),
    ) {
        state.user?.let { user ->
            item(key = "account-header") { SectionHeader(title = stringResource(R.string.settings_account)) }
            item(key = "account") {
                ListItem(
                    headlineContent = { Text(user.displayName) },
                    supportingContent = { Text(user.email ?: state.server?.baseUrl.orEmpty()) },
                    trailingContent = {
                        IconButton(onClick = onSignOut) {
                            Icon(Icons.Rounded.Logout, contentDescription = stringResource(R.string.settings_sign_out))
                        }
                    },
                )
            }
        }

        // Every server this device knows. Switching starts the app afresh
        // against the chosen one, since everything on screen came from the
        // server it is leaving.
        item(key = "servers-header") {
            SectionHeader(
                title = stringResource(R.string.settings_servers),
                actionLabel = stringResource(R.string.settings_add),
                onAction = onAddServer,
            )
        }
        items(state.servers, key = { "server-${it.id}" }) { server ->
            ListItem(
                headlineContent = { Text(server.displayName) },
                supportingContent = {
                    val notSignedIn = stringResource(R.string.settings_not_signed_in)
                    Text(
                        listOfNotNull(
                            server.baseUrl,
                            when (server.state) {
                                is SessionState.Authenticated -> null
                                else -> notSignedIn
                            },
                        ).joinMetadata(),
                    )
                },
                leadingContent = {
                    RadioButton(selected = server.isActive, onClick = null)
                },
                trailingContent = {
                    if (!server.isActive) {
                        IconButton(onClick = { removing = server }) {
                            Icon(
                                Icons.Rounded.Delete,
                                contentDescription =
                                    stringResource(
                                        R.string.settings_forget_server_description,
                                        server.displayName,
                                    ),
                            )
                        }
                    }
                },
                modifier =
                    Modifier
                        .fillMaxWidth()
                        .then(if (server.isActive) Modifier.focusRequester(activeServer) else Modifier)
                        .selectable(
                            selected = server.isActive,
                            role = Role.RadioButton,
                            onClick = { onSwitchServer(server.id) },
                        ),
            )
        }

        // Beside the servers, and above everything that waits on one: a viewer
        // is sent here when the server will not have this device.
        if (state.server
                ?.baseUrl
                .orEmpty()
                .startsWith("https:")
        ) {
            clientCertificateItems(state.clientCertificate, onChooseClientCertificate, onForgetClientCertificate)
        }

        // History and the admin area live here rather than as their own tabs.
        // Neither is a browsing surface, and a five-tab bar that spent two of
        // its slots on screens most viewers open rarely would crowd out the
        // ones they open constantly.
        item(key = "history") {
            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_watch_history)) },
                supportingContent = { Text(stringResource(R.string.settings_watch_history_description)) },
                modifier =
                    Modifier
                        .fillMaxWidth()
                        .remotePlace()
                        .clickable(onClick = onOpenHistory),
            )
        }

        // Shown only to administrators. The server rejects these calls for
        // anyone else regardless, so hiding the row is a courtesy rather than
        // the control. Never on a television: administering is typing, and is
        // done from another device.
        if (state.user?.isAdmin == true && !isTelevision) {
            item(key = "admin") {
                ListItem(
                    headlineContent = { Text(stringResource(R.string.settings_administration)) },
                    supportingContent = { Text(stringResource(R.string.settings_administration_description)) },
                    modifier =
                        Modifier
                            .fillMaxWidth()
                            .clickable(onClick = onOpenAdmin),
                )
            }
        }

        item(key = "appearance-header") { SectionHeader(title = stringResource(R.string.settings_appearance)) }
        item(key = "theme") {
            ChoiceRow(
                title = R.string.settings_theme,
                options = ThemeMode.entries,
                selected = preferences.themeMode,
                label = ThemeMode::label,
                onSelect = onThemeMode,
            )
        }
        if (supportsDynamicColor && !isTelevision) {
            item(key = "palette") {
                ChoiceRow(
                    title = R.string.settings_colour,
                    options = PaletteSource.entries,
                    selected = preferences.paletteSource,
                    label = PaletteSource::label,
                    onSelect = onPaletteSource,
                )
            }
        }

        item(key = "playback-header") { SectionHeader(title = stringResource(R.string.settings_playback)) }
        item(key = "quality") {
            ChoiceRow(
                title = R.string.settings_preferred_quality,
                options = QualityPreference.entries,
                selected = preferences.quality,
                label = QualityPreference::label,
                onSelect = onQuality,
            )
        }
        item(key = "autoplay") {
            SwitchRow(
                title = R.string.settings_autoplay_next,
                subtitle = null,
                checked = preferences.autoPlayNext,
                onChange = onAutoPlayNext,
            )
        }
        skipPreferenceItems(skips = preferences.skips, onChange = onSkips)
        item(key = "software-decode") {
            SwitchRow(
                title = R.string.settings_software_decode,
                // The honest description, not a reassuring one: Beam never
                // transcodes, so the alternative to software decoding is not
                // playing the file at all.
                subtitle = R.string.settings_software_decode_description,
                checked = preferences.allowSoftwareDecode,
                onChange = onAllowSoftwareDecode,
            )
        }
        state.languages?.let { languages ->
            languagePreferenceItems(languages = languages, onChange = onLanguagePreferences)
        }

        if (!isTelevision) {
            item(key = "downloads-header") { SectionHeader(title = stringResource(R.string.settings_downloads)) }
            item(key = "cellular") {
                SwitchRow(
                    title = R.string.settings_download_over_cellular,
                    subtitle = R.string.settings_download_over_cellular_description,
                    checked = preferences.downloadOverCellular,
                    onChange = onDownloadOverCellular,
                )
            }
        }

        if (state.sessions.isNotEmpty()) {
            item(key = "devices-header") { SectionHeader(title = stringResource(R.string.settings_signed_in_devices)) }
            items(state.sessions, key = { it.id }) { session ->
                ListItem(
                    overlineContent =
                        if (session.isCurrent) {
                            { Text(stringResource(R.string.settings_this_device)) }
                        } else {
                            null
                        },
                    headlineContent = { Text(session.name) },
                    supportingContent = {
                        val lastActive =
                            stringResource(
                                R.string.settings_last_active,
                                DateFormat
                                    .getDateInstance()
                                    .format(Date(session.lastActiveUnix * MILLIS_PER_SECOND)),
                            )
                        Text("${session.ip}\n$lastActive")
                    },
                    trailingContent = {
                        val revoke = stringResource(R.string.settings_revoke_session, session.name)
                        TextButton(
                            onClick = { onRevokeSession(session.id) },
                            modifier = Modifier.semantics { contentDescription = revoke },
                        ) {
                            Text(stringResource(R.string.settings_revoke))
                        }
                    },
                )
            }
            item(key = "sign-out-everywhere") {
                ListItem(
                    headlineContent = { Text(stringResource(R.string.settings_sign_out_everywhere)) },
                    modifier = Modifier.clickable { confirmingSignOutEverywhere = true },
                )
            }
        }

        if (state.trustedCertificates.isNotEmpty()) {
            item(
                key = "certificates-header",
            ) { SectionHeader(title = stringResource(R.string.settings_trusted_certificates)) }
            items(state.trustedCertificates, key = { it }) { fingerprint ->
                ListItem(
                    headlineContent = {
                        Text(
                            text = fingerprint,
                            style = BeamTextStyles.Code,
                        )
                    },
                )
            }
            item(key = "forget-certificates") {
                ListItem(
                    headlineContent = { Text(stringResource(R.string.settings_forget_certificates)) },
                    supportingContent = {
                        Text(stringResource(R.string.settings_forget_certificates_description))
                    },
                    modifier = Modifier.clickable(onClick = onForgetCertificates),
                )
            }
        }

        aboutItems(appVersion = appVersion, serverVersion = state.serverVersion)
    }
}

@Composable
private fun <T> ChoiceRow(
    @StringRes title: Int,
    options: List<T>,
    selected: T,
    label: (T) -> Int,
    onSelect: (T) -> Unit,
) {
    // Cycles rather than opening a menu: every one of these has three options
    // at most, and a tap that changes the value immediately is less work than
    // a menu that has to be opened, read, and dismissed.
    ListItem(
        headlineContent = { Text(stringResource(title)) },
        supportingContent = { Text(stringResource(label(selected))) },
        modifier =
            Modifier
                .fillMaxWidth()
                .clickable {
                    val next = options[(options.indexOf(selected) + 1) % options.size]
                    onSelect(next)
                },
    )
}

@Composable
private fun SwitchRow(
    @StringRes title: Int,
    @StringRes subtitle: Int?,
    checked: Boolean,
    onChange: (Boolean) -> Unit,
) {
    // One switch, not a row and a switch: the whole row toggles, so it is the
    // row a screen reader announces -- its title, "switch", on or off -- and
    // the switch inside it is drawn only, rather than being a second control
    // that says nothing about what it switches.
    ListItem(
        headlineContent = { Text(stringResource(title)) },
        supportingContent = subtitle?.let { { Text(stringResource(it)) } },
        trailingContent = { Switch(checked = checked, onCheckedChange = null) },
        modifier =
            Modifier
                .fillMaxWidth()
                .toggleable(value = checked, role = Role.Switch, onValueChange = onChange),
    )
}

private const val MILLIS_PER_SECOND = 1_000L

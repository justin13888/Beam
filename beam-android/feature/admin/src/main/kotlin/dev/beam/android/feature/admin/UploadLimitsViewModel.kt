package dev.beam.android.feature.admin

import androidx.annotation.StringRes
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.ffi.repository.AdminRepository
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.UploadLimits
import uniffi.beam_client_core.UploadLimitsChange
import java.math.BigDecimal
import java.math.RoundingMode
import java.text.DecimalFormatSymbols
import javax.inject.Inject

/** One of the two upload limits, and what the page says of it. */
public enum class UploadLimit(
    @param:StringRes internal val label: Int,
    @param:StringRes internal val help: Int,
    @param:StringRes internal val remove: Int,
    @param:StringRes internal val removed: Int,
) {
    /** Every stream and download together. */
    SERVER(
        R.string.admin_upload_limit_server,
        R.string.admin_upload_limit_server_help,
        R.string.admin_upload_limit_server_remove,
        R.string.admin_upload_limit_server_removed,
    ),

    /** Each user's streams and downloads together. */
    PER_USER(
        R.string.admin_upload_limit_per_user,
        R.string.admin_upload_limit_per_user_help,
        R.string.admin_upload_limit_per_user_remove,
        R.string.admin_upload_limit_per_user_removed,
    ),
}

/** This limit's rate in kilobits per second; null for no limit. */
internal operator fun UploadLimits.get(limit: UploadLimit): UInt? =
    when (limit) {
        UploadLimit.SERVER -> serverKbps
        UploadLimit.PER_USER -> perUserKbps
    }

/** What the upload limits page shows. */
public data class UploadLimitsUiState(
    /** The limits in force; null until they are read. */
    val inForce: UploadLimits? = null,
    /** What was typed and is not saved. A field missing here follows the server. */
    val typed: Map<UploadLimit, String> = emptyMap(),
    /** The fields whose value is no rate the server takes. */
    val refused: Set<UploadLimit> = emptySet(),
    /** Whether a read or a change is in flight. */
    val isBusy: Boolean = true,
    /** Why the limits could not be read, when there are none to show. */
    val error: UiText? = null,
    /** Whether reading them again could work. */
    val isRetryable: Boolean = false,
    /** The result of the last action, for the snackbar. */
    val message: UiText? = null,
) {
    /** What [limit]'s field holds. */
    internal fun text(limit: UploadLimit): String = typed[limit] ?: inForce?.get(limit)?.let(::formatMbps).orEmpty()
}

/** Reads and changes how fast files may leave the server. */
@HiltViewModel
public class UploadLimitsViewModel
    @Inject
    constructor(
        private val admin: AdminRepository,
    ) : ViewModel() {
        private val mutableState = MutableStateFlow(UploadLimitsUiState())
        public val state: StateFlow<UploadLimitsUiState> = mutableState.asStateFlow()

        private var work: Job? = null

        init {
            refresh()
        }

        /** Read the limits in force again, keeping what is typed. */
        public fun refresh() {
            launchUnlessBusy {
                val limits = admin.uploadLimits()
                mutableState.update { it.copy(inForce = limits) }
            }
        }

        /** Put [text] in [limit]'s field; nothing is sent until [save]. */
        public fun type(
            limit: UploadLimit,
            text: String,
        ) {
            mutableState.update { it.copy(typed = it.typed + (limit to text), refused = it.refused - limit) }
        }

        /** Put both fields in force, a blank one as no limit. */
        public fun save() {
            val state = mutableState.value
            val inForce = state.inForce ?: return
            val asked =
                UploadLimit.entries.associateWith { limit ->
                    state.typed[limit]?.let(::parseMbps) ?: AskedRate.Rate(inForce[limit])
                }
            val refused = asked.filterValues { it == AskedRate.Invalid }.keys
            mutableState.update { it.copy(refused = refused) }
            if (refused.isNotEmpty()) return
            val kbps = asked.mapValues { (_, rate) -> (rate as AskedRate.Rate).kbps }
            change(
                UploadLimits(kbps[UploadLimit.SERVER], kbps[UploadLimit.PER_USER]),
                settles = UploadLimit.entries.toSet(),
                done = R.string.admin_upload_limits_saved,
            )
        }

        /** Lift [limit] alone, whatever is typed in the other's field. */
        public fun remove(limit: UploadLimit) {
            val inForce = mutableState.value.inForce ?: return
            change(
                when (limit) {
                    UploadLimit.SERVER -> inForce.copy(serverKbps = null)
                    UploadLimit.PER_USER -> inForce.copy(perUserKbps = null)
                },
                settles = setOf(limit),
                done = limit.removed,
            )
        }

        /** Return to the limits the server was configured with. */
        public fun useConfigured() {
            launchUnlessBusy(R.string.admin_upload_limits_save_failed) {
                val limits = admin.clearUploadLimits()
                settle(limits, UploadLimit.entries.toSet(), R.string.admin_upload_limits_configured)
            }
        }

        /** Dismiss the last message. */
        public fun clearMessage() {
            mutableState.update { it.copy(message = null) }
        }

        private fun change(
            limits: UploadLimits,
            settles: Set<UploadLimit>,
            @StringRes done: Int,
        ) {
            launchUnlessBusy(R.string.admin_upload_limits_save_failed) {
                when (val change = admin.setUploadLimits(limits)) {
                    is UploadLimitsChange.Made -> {
                        settle(change.limits, settles, done)
                    }

                    is UploadLimitsChange.Refused -> {
                        val refused =
                            setOfNotNull(
                                UploadLimit.SERVER.takeIf { change.server },
                                UploadLimit.PER_USER.takeIf { change.perUser },
                            )
                        mutableState.update { it.copy(refused = refused) }
                    }
                }
            }
        }

        /** Show [limits] as in force, in place of what was typed for [settled]. */
        private fun settle(
            limits: UploadLimits,
            settled: Set<UploadLimit>,
            @StringRes done: Int,
        ) {
            mutableState.update {
                it.copy(
                    inForce = limits,
                    typed = it.typed - settled,
                    refused = it.refused - settled,
                    message = uiText(done),
                )
            }
        }

        /**
         * One request at a time: an earlier read's answer must not undo a later
         * change's. [notDone] says what a failure left undone.
         */
        private fun launchUnlessBusy(
            @StringRes notDone: Int? = null,
            request: suspend () -> Unit,
        ) {
            if (work?.isActive == true) return
            mutableState.update { it.copy(isBusy = true, error = null) }
            work =
                viewModelScope.launch {
                    try {
                        request()
                    } catch (failure: BeamException) {
                        val reason = failure.toFailure()
                        mutableState.update {
                            if (it.inForce == null) {
                                it.copy(error = reason.message, isRetryable = reason.retryable)
                            } else {
                                it
                                    .copy(
                                        message =
                                            UiText
                                                .Joined(
                                                    listOfNotNull(notDone?.let { id -> uiText(id) }, reason.message),
                                                ),
                                    )
                            }
                        }
                    }
                    mutableState.update { it.copy(isBusy = false) }
                }
        }
    }

/** The least and most a refusal says to enter. The server's bounds, which it alone enforces. */
internal const val LEAST_KBPS: UInt = 500u
internal const val MOST_KBPS: UInt = 100_000_000u

/** What a field asks for. */
internal sealed interface AskedRate {
    /** [kbps] kilobits per second; null for no limit. */
    data class Rate(
        val kbps: UInt?,
    ) : AskedRate

    /** Not a number, or one no server takes. */
    data object Invalid : AskedRate
}

/** Read a field in megabits per second, its decimal separator the device's own. */
internal fun parseMbps(text: String): AskedRate {
    val typed = text.trim()
    if (typed.isEmpty()) return AskedRate.Rate(null)
    val separator = Regex.escape(decimalSeparator().toString())
    if (!Regex("[0-9]+($separator[0-9]*)?|$separator[0-9]+").matches(typed)) return AskedRate.Invalid
    val kbps =
        BigDecimal(typed.replace(decimalSeparator(), '.'))
            .movePointRight(KBPS_DIGITS)
            .setScale(0, RoundingMode.HALF_UP)
    return kbps.toPlainString().toUIntOrNull()?.let(AskedRate::Rate) ?: AskedRate.Invalid
}

/** [kbps] in megabits per second, as [parseMbps] reads it: 7500 is "7.5", and nothing is grouped. */
internal fun formatMbps(kbps: UInt): String =
    BigDecimal(kbps.toLong())
        .movePointLeft(KBPS_DIGITS)
        .stripTrailingZeros()
        .toPlainString()
        .replace('.', decimalSeparator())

private fun decimalSeparator(): Char = DecimalFormatSymbols.getInstance().decimalSeparator

/** How many decimal places a megabit has in kilobits. */
private const val KBPS_DIGITS = 3

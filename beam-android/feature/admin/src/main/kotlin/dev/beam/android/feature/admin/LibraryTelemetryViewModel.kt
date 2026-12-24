package dev.beam.android.feature.admin

import androidx.annotation.StringRes
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.beam.android.core.ffi.repository.AdminRepository
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.CountRange
import uniffi.beam_client_core.FileSizeRange
import uniffi.beam_client_core.LibraryTelemetryPreview
import uniffi.beam_client_core.TotalSizeRange
import javax.inject.Inject

/**
 * The anonymous library report the server would send, previewed before an
 * operator opts in (#93). Reading it sends nothing.
 */
@HiltViewModel
public class LibraryTelemetryViewModel
    @Inject
    constructor(
        private val admin: AdminRepository,
    ) : ViewModel() {
        private val mutableState = MutableStateFlow<LoadState<LibraryTelemetryPreview>>(LoadState.Idle)
        public val state: StateFlow<LoadState<LibraryTelemetryPreview>> = mutableState.asStateFlow()

        init {
            refresh()
        }

        /** Read the preview again: the report describes the library as it is now. */
        public fun refresh() {
            val previous = (mutableState.value as? LoadState.Success)?.value
            mutableState.value = LoadState.Loading(previous)
            viewModelScope.launch {
                mutableState.value =
                    try {
                        LoadState.Success(admin.libraryTelemetryPreview())
                    } catch (failure: BeamException) {
                        val reason = failure.toFailure()
                        LoadState.Failure(reason.message, reason.retryable, previous)
                    }
            }
        }
    }

/** A count range as a person reads it. The report never holds an exact count. */
@StringRes
internal fun CountRange.label(): Int =
    when (this) {
        CountRange.NONE -> R.string.admin_count_none
        CountRange.FROM1_TO9 -> R.string.admin_count_1_to_9
        CountRange.FROM10_TO99 -> R.string.admin_count_10_to_99
        CountRange.FROM100_TO999 -> R.string.admin_count_100_to_999
        CountRange.FROM1000_TO9999 -> R.string.admin_count_1000_to_9999
        CountRange.AT_LEAST10000 -> R.string.admin_count_at_least_10000
        CountRange.UNKNOWN -> R.string.admin_range_unknown
    }

/** A file size range as a person reads it. */
@StringRes
internal fun FileSizeRange.label(): Int =
    when (this) {
        FileSizeRange.UNDER1_GIB -> R.string.admin_file_size_under_1_gib
        FileSizeRange.FROM1_TO4_GIB -> R.string.admin_file_size_1_to_4_gib
        FileSizeRange.FROM4_TO10_GIB -> R.string.admin_file_size_4_to_10_gib
        FileSizeRange.FROM10_TO25_GIB -> R.string.admin_file_size_10_to_25_gib
        FileSizeRange.FROM25_TO50_GIB -> R.string.admin_file_size_25_to_50_gib
        FileSizeRange.AT_LEAST50_GIB -> R.string.admin_file_size_at_least_50_gib
        FileSizeRange.UNKNOWN -> R.string.admin_range_unknown
    }

/** The library's total size range as a person reads it. */
@StringRes
internal fun TotalSizeRange.label(): Int =
    when (this) {
        TotalSizeRange.UNDER100_GIB -> R.string.admin_total_size_under_100_gib
        TotalSizeRange.FROM100_GIB_TO1_TIB -> R.string.admin_total_size_100_gib_to_1_tib
        TotalSizeRange.FROM1_TO10_TIB -> R.string.admin_total_size_1_to_10_tib
        TotalSizeRange.FROM10_TO50_TIB -> R.string.admin_total_size_10_to_50_tib
        TotalSizeRange.AT_LEAST50_TIB -> R.string.admin_total_size_at_least_50_tib
        TotalSizeRange.UNKNOWN -> R.string.admin_range_unknown
    }

/**
 * Where the report goes, for the operator deciding whether to opt in: a
 * server with no collector configured sends nothing at all.
 */
internal fun LibraryTelemetryPreview.destinationSummary(): UiText =
    if (!destinationConfigured) {
        uiText(R.string.admin_library_telemetry_not_sending)
    } else {
        uiText(
            R.string.admin_library_telemetry_sending_to,
            destinationOrigin ?: uiText(R.string.admin_library_telemetry_configured_collector),
        )
    }

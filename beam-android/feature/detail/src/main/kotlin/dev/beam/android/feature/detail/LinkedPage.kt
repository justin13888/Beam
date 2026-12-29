package dev.beam.android.feature.detail

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.beam.android.core.designsystem.component.BeamErrorState
import dev.beam.android.core.designsystem.component.BeamLoading
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.model.uiText
import dev.beam.android.core.model.valueOrNull
import dev.beam.android.core.ui.asString
import dev.beam.android.core.ui.clearOfNavigationBar
import dev.beam.android.core.ui.entryFocus
import dev.beam.android.core.ui.rememberEntryFocus
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException

/**
 * A page a title's page leads to -- a collection's, a person's -- read whole
 * from the server.
 *
 * @param notFound what to say of one the server does not have, or does not
 *   show this viewer: it answers both alike.
 */
public abstract class LinkedPageViewModel<T>(
    @param:StringRes private val notFound: Int,
) : ViewModel() {
    private val mutableState = MutableStateFlow<LoadState<T>>(LoadState.Idle)
    public val state: StateFlow<LoadState<T>> = mutableState.asStateFlow()

    /** Ask the server for it. */
    protected abstract suspend fun load(): T

    /** Load the page, or load it again. */
    public fun refresh() {
        mutableState.value = LoadState.Loading(mutableState.value.valueOrNull)
        viewModelScope.launch {
            mutableState.value =
                try {
                    LoadState.Success(load())
                } catch (_: BeamException.NotFound) {
                    LoadState.Failure(uiText(notFound), retryable = false)
                } catch (failure: BeamException) {
                    val reason = failure.toFailure()
                    LoadState.Failure(reason.message, reason.retryable, mutableState.value.valueOrNull)
                }
        }
    }
}

/** What [state] holds as [content] shows it, or why it holds nothing. */
@Composable
internal fun <T> LinkedPage(
    state: LoadState<T>,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable (T) -> Unit,
) {
    val value = state.valueOrNull
    Box(modifier = modifier.fillMaxSize()) {
        when {
            value != null -> {
                content(value)
            }

            state is LoadState.Failure -> {
                BeamErrorState(
                    message = state.message.asString(),
                    onRetry = onRetry.takeIf { state.retryable },
                    modifier = Modifier.clearOfNavigationBar().entryFocus(rememberEntryFocus()),
                )
            }

            else -> {
                BeamLoading()
            }
        }
    }
}

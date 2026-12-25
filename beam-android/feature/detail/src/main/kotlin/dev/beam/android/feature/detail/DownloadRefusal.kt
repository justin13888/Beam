package dev.beam.android.feature.detail

import dev.beam.android.core.ffi.demo.isDemo
import dev.beam.android.core.ffi.repository.ServerRepository
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText

/** Why nothing can be downloaded from the active server, or null where it can. */
internal suspend fun ServerRepository.downloadRefusal(): UiText? {
    val server = runCatching { activeServer() }.getOrNull()
    return when {
        server == null -> uiText(R.string.detail_download_needs_sign_in)
        server.isDemo -> uiText(R.string.detail_download_off_in_demo)
        else -> null
    }
}

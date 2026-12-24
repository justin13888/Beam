package dev.beam.android.feature.admin

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.FilterChip
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import dev.beam.android.core.designsystem.BeamSpacing
import dev.beam.android.core.model.UiText
import dev.beam.android.core.model.uiText
import dev.beam.android.core.model.verbatim
import dev.beam.android.core.ui.asString
import uniffi.beam_client_core.EnrichmentStatus
import uniffi.beam_client_core.MediaEnrichment
import uniffi.beam_client_core.MediaKind
import uniffi.beam_client_core.MetadataField
import uniffi.beam_client_core.PinSource
import kotlin.math.roundToInt

/** The filters the metadata list offers, the unmatched list first. */
internal val statusFilters: List<Pair<EnrichmentStatus?, Int>> =
    listOf(
        EnrichmentStatus.UNMATCHED to R.string.admin_status_unmatched,
        EnrichmentStatus.FAILED to R.string.admin_status_failed,
        EnrichmentStatus.PENDING to R.string.admin_status_pending,
        EnrichmentStatus.ENRICHED to R.string.admin_status_enriched,
        null to R.string.admin_status_all,
    )

/** Titles by enrichment status; a tap opens a title's fix-match and locks. */
@Composable
internal fun MetadataListScreen(
    state: PagedUiState<MediaEnrichment>,
    status: EnrichmentStatus?,
    onStatus: (EnrichmentStatus?) -> Unit,
    onBack: () -> Unit,
    onRefresh: () -> Unit,
    onLoadMore: () -> Unit,
    onOpenTitle: (mediaId: String, title: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxSize()) {
        PageHeader(title = stringResource(R.string.admin_section_metadata), onBack = onBack, onRefresh = onRefresh)
        LazyRow(
            contentPadding = PaddingValues(horizontal = BeamSpacing.Medium),
            horizontalArrangement = Arrangement.spacedBy(BeamSpacing.Small),
        ) {
            items(statusFilters, key = { it.first?.name ?: "all" }) { (option, label) ->
                FilterChip(
                    selected = option == status,
                    onClick = { onStatus(option) },
                    label = { Text(stringResource(label)) },
                )
            }
        }
        Box(modifier = Modifier.fillMaxSize()) {
            PagedList(
                state = state,
                empty = stringResource(R.string.admin_metadata_empty),
                key = MediaEnrichment::mediaId,
                onRetry = onRefresh,
                onLoadMore = onLoadMore,
            ) { title ->
                ListItem(
                    overlineContent = { Text(enrichmentOverline(title).asString()) },
                    headlineContent = { Text(titleWithYear(title.title, title.year).asString()) },
                    supportingContent = enrichmentDetail(title)?.let { detail -> { Text(detail.asString()) } },
                    modifier = Modifier.fillMaxWidth().clickable { onOpenTitle(title.mediaId, title.title) },
                )
            }
        }
    }
}

/** A title with its year after it where it has one: `Heat (1995)`. */
internal fun titleWithYear(
    title: String,
    year: UInt?,
): UiText = year?.let { uiText(R.string.admin_title_with_year, title, it.toLong()) } ?: title.verbatim()

/** A title's kind and where its enrichment stands, in a line. */
internal fun enrichmentOverline(enrichment: MediaEnrichment): UiText {
    val kind =
        when (enrichment.kind) {
            MediaKind.MOVIE -> R.string.admin_kind_movie
            MediaKind.SHOW -> R.string.admin_kind_show
        }
    return UiText.Joined(listOf(uiText(kind), uiText(statusLabel(enrichment.status))), separator = " · ")
}

/**
 * What an operator needs to act on a title: why it is not enriched, what it
 * is matched or pinned to, and which fields are locked. Null when there is
 * nothing beyond its status to say.
 */
internal fun enrichmentDetail(enrichment: MediaEnrichment): UiText? =
    listOfNotNull(
        enrichment.lastError?.verbatim(),
        enrichment.pinnedRef?.let { ref ->
            uiText(R.string.admin_pinned_to, ref, uiText(pinSourceLabel(enrichment.pinSource)))
        },
        enrichment.matchedRef?.takeIf { it != enrichment.pinnedRef }?.let { ref ->
            enrichment.matchConfidence
                ?.let { uiText(R.string.admin_matched_to_with_confidence, ref, (it * 100).roundToInt()) }
                ?: uiText(R.string.admin_matched_to, ref)
        },
        enrichment.lockedFields
            .takeIf { it.isNotEmpty() }
            ?.let { fields ->
                uiText(
                    R.string.admin_locked_fields_list,
                    UiText.Joined(fields.map { uiText(fieldLabel(it)) }, separator = ", "),
                )
            },
    ).takeIf { it.isNotEmpty() }?.let { UiText.Joined(it, separator = "\n") }

@StringRes
internal fun statusLabel(status: EnrichmentStatus): Int =
    when (status) {
        EnrichmentStatus.PENDING -> R.string.admin_status_pending
        EnrichmentStatus.ENRICHED -> R.string.admin_status_enriched
        EnrichmentStatus.UNMATCHED -> R.string.admin_status_unmatched
        EnrichmentStatus.FAILED -> R.string.admin_status_failed
        EnrichmentStatus.UNKNOWN -> R.string.admin_status_unknown
    }

@StringRes
private fun pinSourceLabel(source: PinSource?): Int =
    when (source) {
        PinSource.ADMIN -> R.string.admin_pin_source_admin
        PinSource.NFO -> R.string.admin_pin_source_nfo
        PinSource.UNKNOWN, null -> R.string.admin_pin_source_unknown
    }

/** A metadata field as the lock list names it. */
@StringRes
internal fun fieldLabel(field: MetadataField): Int =
    when (field) {
        MetadataField.TITLE -> R.string.admin_field_title
        MetadataField.ORIGINAL_TITLE -> R.string.admin_field_original_title
        MetadataField.DESCRIPTION -> R.string.admin_field_description
        MetadataField.YEAR -> R.string.admin_field_year
        MetadataField.RELEASE_DATE -> R.string.admin_field_release_date
        MetadataField.RUNTIME -> R.string.admin_field_runtime
        MetadataField.POSTER -> R.string.admin_field_poster
        MetadataField.BACKDROP -> R.string.admin_field_backdrop
        MetadataField.RATING -> R.string.admin_field_rating
        MetadataField.GENRES -> R.string.admin_field_genres
    }

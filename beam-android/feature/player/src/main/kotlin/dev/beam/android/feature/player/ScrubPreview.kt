package dev.beam.android.feature.player

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.BiasAlignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImagePainter
import coil3.compose.rememberAsyncImagePainter
import coil3.request.ImageRequest
import coil3.toBitmap
import dev.beam.android.core.ui.Format
import uniffi.beam_client_core.Chapter
import uniffi.beam_client_core.Trickplay
import uniffi.beam_client_core.TrickplayTile
import uniffi.beam_client_core.trickplayTile
import kotlin.math.roundToInt

/**
 * The moment under the viewer's finger: its picture, where the server has
 * made one, over its time.
 *
 * Composed only while scrubbing, which is what keeps a sheet from being asked
 * for before then. The seek bar says the time to a screen reader itself.
 */
@Composable
internal fun ScrubPreview(
    fraction: Float,
    positionMs: Long,
    trickplay: Trickplay?,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxWidth().clearAndSetSemantics {}) {
        Column(
            modifier = Modifier.align(BiasAlignment.Horizontal(fraction * 2 - 1)),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            if (trickplay != null) {
                trickplayTile(trickplay, positionMs)?.let { TilePicture(trickplay, it) }
            }
            Text(text = Format.timecode(positionMs / 1_000.0), style = MaterialTheme.typography.titleMedium)
        }
    }
}

/** One tile cut from its sheet, which the app's image loader fetches as it does artwork, and once. */
@Composable
private fun TilePicture(
    trickplay: Trickplay,
    tile: TrickplayTile,
) {
    val context = LocalContext.current
    val request =
        remember(context, tile.sheetUrl) {
            // Whole: a sheet scaled to the size it is drawn at would be a grid of specks.
            ImageRequest
                .Builder(context)
                .data(tile.sheetUrl)
                .size(coil3.size.Size.ORIGINAL)
                .build()
        }
    val state by rememberAsyncImagePainter(request).state.collectAsState()
    val sheet =
        (state as? AsyncImagePainter.State.Success)
            ?.result
            ?.image
            ?.let { remember(it) { it.toBitmap().asImageBitmap() } } ?: return
    // The loader may have shrunk a sheet too large to draw.
    val scale = sheet.width.toFloat() / (trickplay.columns * trickplay.tileWidth).toInt()
    val width = trickplay.tileWidth.toInt() * scale
    val height = trickplay.tileHeight.toInt() * scale
    Canvas(
        Modifier
            .width(TileWidth)
            .aspectRatio(trickplay.tileWidth.toFloat() / trickplay.tileHeight.toFloat())
            .clip(RoundedCornerShape(8.dp)),
    ) {
        drawImage(
            image = sheet,
            srcOffset =
                IntOffset((tile.column.toInt() * width).roundToInt(), (tile.row.toInt() * height).roundToInt()),
            srcSize = IntSize(width.roundToInt(), height.roundToInt()),
            dstSize = IntSize(size.width.roundToInt(), size.height.roundToInt()),
        )
    }
}

/** A mark on the seek bar where each chapter but the first begins. */
internal fun Modifier.chapterMarks(
    chapters: List<Chapter>,
    durationMs: Long?,
    color: Color,
): Modifier {
    if (durationMs == null || chapters.size < 2) return this
    return drawWithContent {
        drawContent()
        val inset = ThumbWidth.toPx() / 2
        val track = size.width - inset * 2
        val mark = Size(ChapterMarkWidth.toPx(), ChapterMarkHeight.toPx())
        for (chapter in chapters.drop(1)) {
            val along = chapter.startMs.toFloat() / durationMs
            if (along !in 0f..1f) continue
            val x = inset + track * if (layoutDirection == LayoutDirection.Rtl) 1 - along else along
            drawRect(color, Offset(x - mark.width / 2, (size.height - mark.height) / 2), mark)
        }
    }
}

private val TileWidth = 192.dp

/** The Material slider's own thumb, half of which the track is inset by at each end. */
private val ThumbWidth = 4.dp
private val ChapterMarkWidth = 2.dp
private val ChapterMarkHeight = 16.dp

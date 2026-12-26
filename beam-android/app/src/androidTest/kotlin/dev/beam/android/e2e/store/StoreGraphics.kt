package dev.beam.android.e2e.store

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.drawable.AdaptiveIconDrawable
import androidx.test.platform.app.InstrumentationRegistry
import dev.beam.android.e2e.E2eStack
import dev.beam.android.e2e.shell
import dev.beam.android.R as AppR

// Play's icon and feature graphic, drawn from the launcher icon the app
// ships, so neither can be a different mark from the one on the home screen.

private val context get() = InstrumentationRegistry.getInstrumentation().targetContext

private fun launcherIcon(): AdaptiveIconDrawable = context.getDrawable(AppR.mipmap.ic_launcher) as AdaptiveIconDrawable

/**
 * Play's 512 px icon: the full square, since Play rounds the corners itself.
 *
 * An adaptive icon's layers are 108dp of which a launcher shows the middle
 * 72, so they are drawn half as large again and centred.
 */
internal fun drawIcon() {
    val bitmap = Bitmap.createBitmap(ICON_PX, ICON_PX, Bitmap.Config.ARGB_8888)
    val canvas = Canvas(bitmap)
    val bleed = ICON_PX / 4
    val icon = launcherIcon()
    for (layer in listOf(icon.background, icon.foreground)) {
        layer.setBounds(-bleed, -bleed, ICON_PX + bleed, ICON_PX + bleed)
        layer.draw(canvas)
    }
    save(bitmap, "icon.png")
}

/**
 * Play's 1024 x 500 feature graphic: the icon's mark and the app's name on the
 * icon's own ground. Everything sits in the middle, because Play crops the
 * edges and lays a play button over it where it likes.
 */
internal fun drawFeatureGraphic() {
    val bitmap = Bitmap.createBitmap(FEATURE_WIDTH, FEATURE_HEIGHT, Bitmap.Config.ARGB_8888)
    val canvas = Canvas(bitmap)
    val icon = launcherIcon()
    val overflow = (FEATURE_WIDTH - FEATURE_HEIGHT) / 2
    icon.background.setBounds(0, -overflow, FEATURE_WIDTH, FEATURE_HEIGHT + overflow)
    icon.background.draw(canvas)

    val name =
        Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.WHITE
            textSize = NAME_PX
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        }
    val tagline =
        Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.WHITE
            alpha = TAGLINE_ALPHA
            textSize = TAGLINE_PX
            textAlign = Paint.Align.CENTER
        }
    val title = context.getString(AppR.string.app_name)
    // The mark is the middle 58 of the layer's 108 units, from 26 to 84.
    val unit = MARK_PX / MARK_UNITS
    val left = (FEATURE_WIDTH - MARK_PX - GAP_PX - name.measureText(title)) / 2
    val layerLeft = (left - MARK_START_UNITS * unit).toInt()
    val layerSide = (LAYER_UNITS * unit).toInt()
    val layerTop = MARK_CENTRE_Y - layerSide / 2
    icon.foreground.setBounds(layerLeft, layerTop, layerLeft + layerSide, layerTop + layerSide)
    icon.foreground.draw(canvas)
    val baseline = MARK_CENTRE_Y - (name.ascent() + name.descent()) / 2
    canvas.drawText(title, left + MARK_PX + GAP_PX, baseline, name)
    canvas.drawText(TAGLINE, FEATURE_WIDTH / 2f, TAGLINE_BASELINE, tagline)
    save(bitmap, "featureGraphic.png")
}

/** Through the app's own files: the app cannot write where the shell user keeps the captures. */
private fun save(
    bitmap: Bitmap,
    name: String,
) {
    val file = checkNotNull(context.getExternalFilesDir(null)).resolve(name)
    file.outputStream().use { check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)) { "no PNG encoder" } }
    shell("cp ${file.absolutePath} ${E2eStack.screensDir}/$name")
    file.delete()
}

private const val ICON_PX = 512
private const val FEATURE_WIDTH = 1024
private const val FEATURE_HEIGHT = 500
private const val TAGLINE = "Stream your own video library"
private const val TAGLINE_ALPHA = 0xCC
private const val TAGLINE_PX = 36f
private const val TAGLINE_BASELINE = 385f
private const val NAME_PX = 150f
private const val GAP_PX = 44f
private const val MARK_PX = 170f
private const val MARK_CENTRE_Y = 215
private const val LAYER_UNITS = 108f
private const val MARK_UNITS = 58f
private const val MARK_START_UNITS = 26f

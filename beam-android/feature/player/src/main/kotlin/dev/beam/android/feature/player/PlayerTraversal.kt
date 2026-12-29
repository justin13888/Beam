package dev.beam.android.feature.player

/**
 * The order a screen reader moves through the player in, which is not the
 * order the controls are laid out in.
 *
 * Laid out, the overlay reads corner to corner: the close button and the
 * settings button share the top edge, so they would be read one after the
 * other with the part indicator between or after them, and the up-next card,
 * sitting above the seek bar, would interrupt the transport controls. What a
 * viewer listening needs is where they are, then what is playing, then how to
 * control it: a failure first, since nothing else works until it is dealt
 * with; then the way out and the part they are in; any notice about a switch
 * of file; the way past what is playing, which is not there for long; the
 * transport controls; the seek bar; the up-next offer; and the television to
 * cast to and the settings, as the least often wanted; and last the stats, which
 * are many lines and there only when asked for.
 */
internal object PlayerTraversal {
    const val ERROR: Float = 0f
    const val CLOSE: Float = 1f
    const val PART: Float = 2f
    const val DOWNGRADE: Float = 3f
    const val SKIP: Float = 4f
    const val TRANSPORT: Float = 5f
    const val SCRUBBER: Float = 6f
    const val UP_NEXT: Float = 7f
    const val CAST: Float = 8f
    const val SETTINGS: Float = 9f
    const val STATS: Float = 10f
}

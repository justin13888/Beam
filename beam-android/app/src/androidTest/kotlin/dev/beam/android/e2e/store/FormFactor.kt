package dev.beam.android.e2e.store

/** A screen the listing shows, in the order Play shows them. */
internal enum class Shot {
    Home,
    Detail,
    Player,
    Explore,
    Libraries,
    Downloads,
    History,
    Settings,
}

/** A window size in pixels. */
internal data class Size(
    val width: Int,
    val height: Int,
)

/**
 * One kind of device Play asks for screenshots of, in the sizes it takes
 * (`PlayAssetsTask` checks them): the directory the captures go to, the
 * window the app is given, and the shots taken in it.
 *
 * @property overrides the shots taken at another size than [size].
 */
internal enum class FormFactor(
    val directory: String,
    val size: Size,
    val density: Int,
    val shots: List<Shot> = Shot.entries,
    private val overrides: Map<Shot, Size> = emptyMap(),
) {
    /** 411dp wide; the film is watched with the phone on its side. */
    Phone(
        "phoneScreenshots",
        Size(1080, 1920),
        density = 420,
        overrides = mapOf(Shot.Player to Size(1920, 1080)),
    ),

    /** 600dp wide: the medium width class. */
    SevenInch(
        "sevenInchScreenshots",
        Size(1080, 1920),
        density = 288,
        overrides = mapOf(Shot.Player to Size(1920, 1080)),
    ),

    /** 1280dp wide: the expanded width class. */
    TenInch("tenInchScreenshots", Size(2560, 1440), density = 320),

    /**
     * Play asks for the cover screen in 10:16 and the unfolded one in both
     * 1:1 and 4:3, so each shot is another posture of the one device.
     */
    Foldable(
        "foldableScreenshots",
        Size(1080, 1728),
        density = 420,
        shots = listOf(Shot.Home, Shot.Detail, Shot.Player, Shot.Explore),
        overrides =
            mapOf(
                Shot.Detail to Size(2160, 2160),
                Shot.Player to Size(2208, 1656),
                Shot.Explore to Size(2208, 1656),
            ),
    ),
    ;

    fun apply() {
        StoreDevice.resize(size, density)
    }

    /** The size [shot] is taken at, where any shot here has one of its own. */
    fun sizeFor(shot: Shot): Size? = (overrides[shot] ?: size).takeIf { overrides.isNotEmpty() }

    /** `<n>_<shot>.png`, which is the order Play shows them in. */
    fun fileFor(shot: Shot): String = "$directory/${shots.indexOf(shot) + 1}_${shot.name.lowercase()}.png"
}

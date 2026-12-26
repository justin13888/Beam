/** The narrowest width each name covers, widest first. */
const BANDS: readonly [minWidth: number, label: string][] = [
	[3400, "4K"],
	[2400, "1440p"],
	[1800, "1080p"],
	[1200, "720p"],
	[640, "480p"],
];

/**
 * The label for a video of `width` by `height` pixels: `4K`, `1080p`, or the
 * exact dimensions where no name fits. Null when neither is known.
 *
 * The browser counterpart of `beam-client-core/src/resolution.rs`, tested
 * against the same cases, so that a file has one name on every client. Keyed
 * on width: a 2.39:1 rip of a 1080p master is 1920x804, which nobody calls
 * 804p.
 */
export function resolutionLabel(
	width: number | null | undefined,
	height: number | null | undefined,
): string | null {
	const band = BANDS.find(([minWidth]) => (width ?? 0) >= minWidth);
	if (band) return band[1];
	if (!height) return null;
	return width ? `${width}x${height}` : `${height}p`;
}

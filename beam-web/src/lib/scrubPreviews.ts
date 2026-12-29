/**
 * Which picture shows which moment of a film, and what its chapters are, in
 * the shapes the player library takes.
 *
 * The pictures follow `trickplay_tile` in
 * `beam-client-core/src/capability/extras.rs`, tested against its cases.
 */
import type { VTTContent } from "@vidstack/react";
import type { components } from "@/api.gen";

export type Trickplay = components["schemas"]["Trickplay"];
export type Chapter = components["schemas"]["Chapter"];

/** One tile of a sheet, and the seconds it pictures. */
export interface PreviewImage {
	url: string;
	startTime: number;
	endTime: number;
	width: number;
	height: number;
	coords: { x: number; y: number };
}

/**
 * Every tile of `trickplay` with the seconds it pictures. One on a sheet the
 * server did not list is left out, and so is a layout that makes no sense.
 * The last tile also pictures the very end of the file.
 */
export function previewImages(
	{
		interval_ms,
		tile_width,
		tile_height,
		columns,
		rows,
		tile_count,
		sheet_urls,
	}: Trickplay,
	absoluteUrl: (path: string) => string,
): PreviewImage[] {
	const perSheet = columns * rows;
	if (interval_ms <= 0 || perSheet <= 0) return [];
	const urls = sheet_urls.map(absoluteUrl);
	const count = Math.min(tile_count, urls.length * perSheet);
	return Array.from({ length: count }, (_, tile) => {
		const onSheet = tile % perSheet;
		const isLast = tile === tile_count - 1;
		return {
			url: urls[Math.floor(tile / perSheet)],
			startTime: (tile * interval_ms) / 1000,
			endTime: ((tile + (isLast ? 2 : 1)) * interval_ms) / 1000,
			width: tile_width,
			height: tile_height,
			coords: {
				x: (onSheet % columns) * tile_width,
				y: Math.floor(onSheet / columns) * tile_height,
			},
		};
	});
}

/** The chapters as a text track. One without a title is named by its place. */
export function chapterTrack(chapters: readonly Chapter[]): VTTContent {
	return {
		cues: chapters.map(({ start_ms, end_ms, title }, index) => ({
			startTime: start_ms / 1000,
			endTime: end_ms / 1000,
			text: title?.trim() || `Chapter ${index + 1}`,
		})),
	};
}

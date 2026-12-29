import { describe, expect, it } from "vitest";
import { previewImages } from "@/lib/scrubPreviews";

/** Tiles of 160x90 every ten seconds, three across and two down a sheet. */
const sheets = (tile_count: number, sheetCount: number) => ({
	interval_ms: 10_000,
	tile_width: 160,
	tile_height: 90,
	columns: 3,
	rows: 2,
	tile_count,
	sheet_urls: Array.from({ length: sheetCount }, (_, i) => `/sheet-${i}`),
});

/** The sheet, column and row picturing `secs`, found as the player does. */
function pictured(layout: ReturnType<typeof sheets>, secs: number) {
	const image = previewImages(layout, (path) => `https://beam${path}`).find(
		({ startTime, endTime }) => secs >= startTime && secs < endTime,
	);
	return (
		image && [
			image.url,
			image.coords.x / layout.tile_width,
			image.coords.y / layout.tile_height,
		]
	);
}

describe("the picture of a moment", () => {
	it.each([
		[0, ["https://beam/sheet-0", 0, 0]],
		[9.999, ["https://beam/sheet-0", 0, 0]],
		[10, ["https://beam/sheet-0", 1, 0]],
		[59.999, ["https://beam/sheet-0", 2, 1]],
		[60, ["https://beam/sheet-1", 0, 0]],
		// The last of eight, and the end of the file it pictures.
		[79.999, ["https://beam/sheet-1", 1, 0]],
		[80, ["https://beam/sheet-1", 1, 0]],
		[90, undefined],
	])("at %d s is on the right tile", (secs, expected) => {
		expect(pictured(sheets(8, 2), secs)).toEqual(expected);
	});

	it("is missing where its sheet is, and in a layout that makes no sense", () => {
		expect(pictured(sheets(8, 1), 59)).toBeDefined();
		expect(pictured(sheets(8, 1), 60)).toBeUndefined();
		expect(pictured(sheets(0, 0), 0)).toBeUndefined();
		expect(pictured({ ...sheets(8, 2), interval_ms: 0 }, 0)).toBeUndefined();
		expect(pictured({ ...sheets(8, 2), columns: 0 }, 0)).toBeUndefined();
	});
});

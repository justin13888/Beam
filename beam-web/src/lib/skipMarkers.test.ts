import { describe, expect, it } from "vitest";
import {
	type MarkerKind,
	type PlaybackMarker,
	type SkipModes,
	SkipMonitor,
} from "@/lib/skipMarkers";

// The cases of `beam-client-core/src/capability/extras.rs`: a rule that drifts
// from the core's fails here.

const BUTTONS: SkipModes = {
	recap: "button",
	intro: "button",
	credits: "button",
	preview: "button",
};

const marker = (
	kind: MarkerKind,
	start_ms: number,
	end_ms: number,
): PlaybackMarker => ({ kind, start_ms, end_ms });

/** What is offered while playing at `position` in a file 100 seconds long. */
function offered(
	markers: PlaybackMarker[],
	modes: SkipModes,
	position: number,
	durationMs: number | null = 100_000,
) {
	const monitor = new SkipMonitor();
	monitor.load(markers, modes);
	const offer = monitor.offer(position, durationMs, false);
	return (
		offer && [offer.kind, offer.endMs, offer.reachesEnd, offer.isAutomatic]
	);
}

describe("the skip offered", () => {
	it.each([
		[9_999, null],
		[10_000, ["intro", 20_000, false, false]],
		[15_000, ["intro", 20_000, false, false]],
		[19_999, ["intro", 20_000, false, false]],
		[20_000, null],
	])("shows exactly while its span plays: %i", (position, expected) => {
		const markers = [marker("intro", 10_000, 20_000)];
		expect(offered(markers, BUTTONS, position)).toEqual(expected);
	});

	it("joins touching spans, named for what is playing", () => {
		const markers = [
			marker("intro", 11_000, 20_000),
			marker("recap", 0, 10_000),
		];
		const at = (position: number) => offered(markers, BUTTONS, position);
		expect(at(5_000)).toEqual(["recap", 20_000, false, false]);
		expect(at(10_500)).toEqual(["recap", 20_000, false, false]);
		expect(at(11_000)).toEqual(["intro", 20_000, false, false]);

		const apart = [marker("recap", 0, 10_000), marker("intro", 11_001, 20_000)];
		expect(offered(apart, BUTTONS, 5_000)).toEqual([
			"recap",
			10_000,
			false,
			false,
		]);
		const nested = [marker("recap", 0, 20_000), marker("intro", 5_000, 10_000)];
		expect(offered(nested, BUTTONS, 6_000)).toEqual([
			"intro",
			20_000,
			false,
			false,
		]);
	});

	it("keeps spans treated differently apart", () => {
		const markers = [
			marker("recap", 0, 10_000),
			marker("intro", 10_000, 20_000),
		];
		const recapAlone: SkipModes = { ...BUTTONS, recap: "automatic" };
		expect(offered(markers, recapAlone, 0)).toEqual([
			"recap",
			10_000,
			false,
			true,
		]);
		expect(offered(markers, recapAlone, 10_000)).toEqual([
			"intro",
			20_000,
			false,
			false,
		]);
		const noIntro: SkipModes = { ...BUTTONS, intro: "off" };
		expect(offered(markers, noIntro, 0)).toEqual([
			"recap",
			10_000,
			false,
			false,
		]);
		expect(offered(markers, noIntro, 15_000)).toBeNull();

		const overlapping = [
			marker("intro", 0, 20_000),
			marker("recap", 5_000, 10_000),
		];
		expect(offered(overlapping, recapAlone, 6_000)).toEqual([
			"recap",
			10_000,
			false,
			true,
		]);
	});

	it("runs to the end unless a scene follows the credits", () => {
		const reachesEnd = (
			markers: PlaybackMarker[],
			durationMs: number | null = 100_000,
		) => offered(markers, BUTTONS, 90_000, durationMs)?.[2];
		expect(reachesEnd([marker("credits", 90_000, 95_000)])).toBe(true);
		expect(reachesEnd([marker("credits", 90_000, 94_999)])).toBe(false);
		expect(reachesEnd([marker("credits", 90_000, 95_000)], null)).toBe(false);
		expect(
			offered(
				[marker("credits", 80_000, 90_000), marker("preview", 90_000, 100_000)],
				BUTTONS,
				80_000,
			),
		).toEqual(["credits", 100_000, true, false]);
	});

	it("asks whoever moves into a span, until they leave it", () => {
		const markers = [marker("intro", 10_000, 20_000)];
		const modes: SkipModes = { ...BUTTONS, intro: "automatic" };
		const monitor = new SkipMonitor();
		monitor.load(markers, modes);
		const isAutomatic = (position: number, isSeek: boolean) =>
			monitor.offer(position, null, isSeek)?.isAutomatic;
		expect(isAutomatic(10_000, false)).toBe(true);
		expect(isAutomatic(15_000, true)).toBe(false);
		expect(isAutomatic(15_500, false)).toBe(false);
		expect(isAutomatic(20_000, false)).toBeUndefined();
		expect(isAutomatic(9_000, true)).toBeUndefined();
		expect(isAutomatic(10_100, false)).toBe(true);

		expect(isAutomatic(15_000, true)).toBe(false);
		monitor.load(markers, modes);
		expect(isAutomatic(15_000, false)).toBe(true);
	});

	it("leaves out a kind this build cannot name", () => {
		const later = marker("sponsor" as MarkerKind, 0, 50_000);
		expect(offered([later], BUTTONS, 1_000)).toBeNull();
	});
});

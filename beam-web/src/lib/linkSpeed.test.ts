import { describe, expect, it } from "vitest";
import * as factory from "@/test/factories";
import {
	LinkSpeeds,
	measuredBps,
	REMEMBERED_MS,
	REMEMBERED_PLAYING_MS,
	requiredBps,
} from "./linkSpeed";

// The core's own cases: `capability/link_speed.rs` in beam-client-core.

describe("requiredBps", () => {
	it.each([
		["the whole file's average", 900_000_000, 3_600, 5_000_000, 2_500_000],
		["the picture's rate without a length", 1, null, 4_000_000, 5_000_000],
		["the picture's rate for no length at all", 1, 0, 4_000_000, 5_000_000],
		["nothing where neither is known", 1, null, null, null],
	])("goes by %s", (_, size_bytes, duration_secs, bit_rate, needed) => {
		const [video] = factory.mediaSource().video_tracks;
		const video_tracks = [{ ...video, bit_rate }];
		const source = factory.mediaSource({
			size_bytes,
			duration_secs,
			video_tracks,
		});
		expect(requiredBps(source)).toBe(needed);
	});
});

describe("measuredBps", () => {
	const arrivals = (...points: [atMs: number, bytes: number][]) =>
		points.map(([atMs, bytes]) => ({ atMs, bytes }));

	it("leaves out the time the connection took to get going", () => {
		const slowStart = arrivals(
			[0, 1_000],
			[500, 20_000],
			[1_000, 125_000],
			[1_500, 750_000],
			[2_000, 1_375_000],
		);
		expect(measuredBps(slowStart)).toBe(10_000_000);
	});

	it.each([
		["nothing", arrivals()],
		["one lump", arrivals([0, 4_000_000])],
		["too little", arrivals([0, 0], [1_000, 16_383])],
	])("says nothing of a link that brought %s", (_, points) => {
		expect(measuredBps(points)).toBeNull();
	});

	it("takes a link too fast to time for a fast one", () => {
		const atOnce = arrivals([5, 0], [5, 4_000_000]);
		expect(measuredBps(atOnce)).toBeGreaterThan(1_000_000_000);
	});
});

describe("LinkSpeeds", () => {
	it.each([
		["before a first play", REMEMBERED_MS],
		["while films play", REMEMBERED_PLAYING_MS],
	])(
		"believes a measurement for a while %s, and for its own network",
		(_, believedMs) => {
			let now = 1_000;
			const speeds = new LinkSpeeds(() => now);
			speeds.remember("wifi", 5);
			expect(speeds.find("wifi", believedMs)).toBe(5);
			expect(speeds.find("cellular", believedMs)).toBeNull();
			now += believedMs - 1;
			expect(speeds.find("wifi", believedMs)).toBe(5);
			now += 1;
			expect(speeds.find("wifi", believedMs)).toBeNull();
		},
	);
});

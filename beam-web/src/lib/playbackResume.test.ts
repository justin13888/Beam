import { describe, expect, it } from "vitest";
import * as factory from "@/test/factories";
import {
	carryPosition,
	linkedPoint,
	NEAR_END_FRACTION,
	partAbsoluteMs,
	partLocate,
	resumePoint,
	startPositionSecs,
	type TimelinePart,
} from "./playbackResume";

// The first two blocks are the core's own cases: `timeline.rs` and
// `catalog/watching.rs` in beam-client-core.

function parts(...durations: (number | null)[]): TimelinePart[] {
	return durations.map((duration_secs) => ({ duration_secs }));
}

const twoParts = parts(3_000, 2_800);

describe("the parts of a source laid end to end", () => {
	it("counts every part before a position in a later one", () => {
		expect(partAbsoluteMs(twoParts, 1, 600_000)).toBe(3_600_000);
		expect(partAbsoluteMs(twoParts, 0, 600_000)).toBe(600_000);
	});

	it("finds a moment of the film in the part that holds it", () => {
		expect(partLocate(twoParts, 2_999_999)).toEqual({
			index: 0,
			offsetMs: 2_999_999,
		});
		expect(partLocate(twoParts, 3_000_000)).toEqual({ index: 1, offsetMs: 0 });
		expect(partLocate(twoParts, 3_600_000)).toEqual({
			index: 1,
			offsetMs: 600_000,
		});
	});

	it("locates as the inverse of counting, for every part", () => {
		for (const index of [0, 1]) {
			for (const offsetMs of [0, 1, 1_234_567]) {
				expect(
					partLocate(twoParts, partAbsoluteMs(twoParts, index, offsetMs)),
				).toEqual({ index, offsetMs });
			}
		}
	});

	it("keeps a moment past the end in the last part", () => {
		expect(partLocate(twoParts, 6_000_000)).toEqual({
			index: 1,
			offsetMs: 3_000_000,
		});
	});

	it("ends what can be placed at a part of unknown length", () => {
		const unknown = parts(1, null, 1);
		expect(partLocate(unknown, 5_000)).toEqual({ index: 1, offsetMs: 4_000 });
		expect(partAbsoluteMs(unknown, 2, 50)).toBe(50);
	});

	it("maps a position in a whole file to itself", () => {
		expect(partLocate(parts(null), 42_000)).toEqual({
			index: 0,
			offsetMs: 42_000,
		});
		expect(partAbsoluteMs(parts(null), 0, 42_000)).toBe(42_000);
	});

	it("reads a negative position as the start", () => {
		expect(partLocate(twoParts, -5)).toEqual({ index: 0, offsetMs: 0 });
		expect(partAbsoluteMs(twoParts, 1, -5)).toBe(3_000_000);
	});

	it("counts every part for an index past the last", () => {
		expect(partAbsoluteMs(twoParts, 7, 10)).toBe(5_800_010);
	});

	it("locates to the start of a source with no parts", () => {
		expect(partLocate([], 10_000)).toEqual({ index: 0, offsetMs: 0 });
	});

	it("truncates a fractional duration to the millisecond", () => {
		const fractional = parts(1.0009, 1);
		expect(partAbsoluteMs(fractional, 1, 0)).toBe(1_000);
		expect(partLocate(fractional, 1_000)).toEqual({ index: 1, offsetMs: 0 });
	});
});

describe("startPositionSecs", () => {
	const duration = 1_000;
	const boundary = duration * NEAR_END_FRACTION;

	it.each([
		["none: never started", 0, duration, 0],
		["none: a negative position", -5, duration, 0],
		["none: not a number", Number.NaN, duration, 0],
		["none: infinite", Number.POSITIVE_INFINITY, null, 0],
		["mid", 300, duration, 300],
		["mid: just short of the end", boundary - 1, duration, boundary - 1],
		["near end: at the boundary", boundary, duration, 0],
		["near end: past a short probe", duration + 10, duration, 0],
		["unknown duration resumes", 2_000, null, 2_000],
		["a zero duration is unknown", 300, 0, 300],
	])("%s", (_, position, durationSecs, expected) => {
		expect(startPositionSecs(position, durationSecs)).toBe(expected);
	});
});

function part(fileId: string, duration_secs: number) {
	return {
		file_id: fileId,
		part_number: null,
		size_bytes: 1,
		duration_secs,
		subtitle_tracks: [],
		stream_url: `/v1/files/${fileId}/stream`,
		download_url: `/v1/files/${fileId}/download`,
	};
}

const split = factory.mediaSource({
	file_id: "cd1",
	parts: [part("cd1", 100), part("cd2", 80)],
});
const whole = factory.mediaSource({ file_id: "whole", duration_secs: 180 });

describe("carryPosition", () => {
	it("lands at the same scene, whichever way the version is split", () => {
		expect(carryPosition(split, { index: 1, offsetMs: 5_000 }, whole)).toEqual({
			index: 0,
			offsetMs: 105_000,
		});
		expect(
			carryPosition(whole, { index: 0, offsetMs: 105_000 }, split),
		).toEqual({ index: 1, offsetMs: 5_000 });
	});
});

describe("resumePoint", () => {
	const sources = [split, whole];

	function state(position: number, duration: number, fileId: string | null) {
		return {
			position_secs: position,
			duration_secs: duration,
			last_file_id: fileId,
		};
	}

	it("resumes the part the state names, at the position within it", () => {
		expect(resumePoint(sources, split, state(42, 80, "cd2"))).toEqual({
			index: 1,
			offsetMs: 42_000,
		});
	});

	it("carries a position saved in another version to the chosen one", () => {
		expect(resumePoint(sources, whole, state(42, 80, "cd2"))).toEqual({
			index: 0,
			offsetMs: 142_000,
		});
	});

	it("starts a title stopped near its end from the beginning", () => {
		expect(resumePoint(sources, split, state(79, 80, "cd2"))).toBeNull();
		expect(resumePoint(sources, whole, state(175, 180, "whole"))).toBeNull();
	});

	it("does not take the end of an earlier part for the end of the film", () => {
		expect(resumePoint(sources, split, state(99, 100, "cd1"))).toEqual({
			index: 0,
			offsetMs: 99_000,
		});
	});

	it("reads a position whose file is gone within the chosen version", () => {
		expect(resumePoint(sources, whole, state(30, 180, null))).toEqual({
			index: 0,
			offsetMs: 30_000,
		});
	});

	it("resumes nothing for a title never started, or with no state", () => {
		expect(resumePoint(sources, whole, state(0, 180, null))).toBeNull();
		expect(resumePoint(sources, whole, null)).toBeNull();
	});
});

describe("linkedPoint", () => {
	const part = (file_id: string, duration_secs: number) => ({
		file_id,
		duration_secs,
		size_bytes: 1,
		subtitle_tracks: [],
		stream_url: `/v1/files/${file_id}/stream`,
		download_url: `/v1/files/${file_id}/download`,
	});
	const whole = factory.mediaSource({ file_id: "whole", parts: [] });
	const split = factory.mediaSource({
		file_id: "cd1",
		parts: [part("cd1", 500), part("cd2", 700)],
	});

	it.each([
		["the part itself, in the version that has it", split, "cd2", 1, 0],
		["the same moment, in another version", whole, "cd2", 0, 500_000],
		["the beginning, for a file no version has", split, "gone", 0, 0],
		["the beginning, when no file is named", split, null, 0, 0],
	])("is %s", (_, chosen, fileId, index, offsetMs) => {
		expect(linkedPoint([whole, split], chosen, fileId)).toEqual({
			index,
			offsetMs,
		});
	});
});

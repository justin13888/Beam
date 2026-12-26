import { describe, expect, it } from "vitest";
import * as factory from "@/test/factories";
import {
	episodeCode,
	formatFileSize,
	formatRemaining,
	formatRuntime,
	sourceDetails,
	sourceLabel,
} from "./mediaLabels";

describe("formatRuntime", () => {
	it.each([
		[105, "1h 45m"],
		[120, "2h"],
		[45, "45m"],
		[59.6, "1h"],
		[0, null],
		[null, null],
	])("%s minutes is %s", (minutes, label) => {
		expect(formatRuntime(minutes)).toBe(label);
	});
});

describe("formatRemaining", () => {
	it.each([
		[300, 1200, "15m left"],
		[1190, 1200, "Nearly finished"],
		// A position past the end, as a wrong duration leaves behind.
		[1300, 1200, "Nearly finished"],
		[300, null, null],
	])("%s of %s seconds in, %s", (position, duration, label) => {
		expect(formatRemaining(position, duration)).toBe(label);
	});
});

describe("episodeCode", () => {
	it.each([
		[2, 4, "S2 E4"],
		// Season 0 is a show's specials.
		[0, 1, "S0 E1"],
		[null, 4, "E4"],
		[null, null, null],
	])("season %s episode %s is %s", (season, episode, code) => {
		expect(episodeCode(season, episode)).toBe(code);
	});
});

describe("formatFileSize", () => {
	it.each([
		[999, "999 B"],
		[1000, "1.0 kB"],
		[18_000_000_000, "18.0 GB"],
		[5_000_000_000_000_000, "5000.0 TB"],
	])("%s bytes is %s", (bytes, label) => {
		expect(formatFileSize(bytes)).toBe(label);
	});
});

describe("a version's label", () => {
	const remux = factory.mediaSource({
		edition: "Director's Cut",
		container_format: "matroska,webm",
		size_bytes: 18_000_000_000,
		video_tracks: [
			{
				index: 0,
				codec: "hevc",
				width: 1920,
				height: 804,
				bit_rate: 24_000_000,
				hdr_format: "HDR10",
			},
		],
	});

	it("names it briefly, and in full where versions are compared", () => {
		expect(sourceLabel(remux)).toBe("Director's Cut · 1080p · HEVC");
		expect(sourceDetails(remux)).toBe(
			"Director's Cut · 1080p · HEVC · HDR10 · 24.0 Mbps · MKV · 18.0 GB",
		);
	});

	it("leaves out what the file does not say", () => {
		const bare = factory.mediaSource({
			container_format: null,
			mime_type: null,
			size_bytes: 512,
		});
		expect(sourceLabel(bare)).toBe("Original");
		expect(sourceDetails(bare)).toBe("Original · 512 B");
	});

	it("shows a container it has no name for as the file gives it", () => {
		const odd = factory.mediaSource({
			container_format: "asf",
			size_bytes: 512,
		});
		expect(sourceDetails(odd)).toBe("Original · ASF · 512 B");
	});
});

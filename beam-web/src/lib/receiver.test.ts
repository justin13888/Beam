import { describe, expect, it } from "vitest";
import type { components } from "@/api.gen";
import {
	grantRenewalDelayMs,
	playlist,
	type Receiver,
	receiverSource,
} from "@/lib/receiver";
import { mediaSource } from "@/test/factories";

type MediaSource = components["schemas"]["MediaSource"];

// The cases of `beam-client-core/src/capability/receiver.rs`: a rule that
// drifts from the core's fails here.

const MATROSKA = "matroska,webm";

const video = (codec: string, width: number, height: number) => ({
	index: 0,
	codec,
	width,
	height,
	frame_rate: 24,
	bit_rate: 5_000_000,
	hdr_format: null,
});

const sound = (codec: string, is_default = true) => ({
	index: 1,
	codec,
	language: null,
	title: null,
	channels: 2,
	channel_layout: "stereo",
	sample_rate: 48_000,
	bit_rate: null,
	is_default,
	is_forced: false,
});

const mp4 = (overrides: Partial<MediaSource> = {}) =>
	mediaSource({
		file_id: "file",
		container_format: "mov,mp4,m4a,3gp,3g2,mj2",
		video_tracks: [video("h264", 1920, 1080)],
		audio_tracks: [sound("aac")],
		...overrides,
	});

describe("the version a receiver is handed", () => {
	it.each<[string, Partial<MediaSource>, boolean, boolean]>([
		["1080p H.264", {}, true, true],
		["2160p H.264", { video_tracks: [video("h264", 3840, 2160)] }, false, true],
		["too tall", { video_tracks: [video("h264", 1080, 1920)] }, false, true],
		["HEVC", { video_tracks: [video("hevc", 1920, 1080)] }, false, true],
		["8K HEVC", { video_tracks: [video("hevc", 7680, 4320)] }, false, false],
		[
			"HDR",
			{
				video_tracks: [{ ...video("h264", 1920, 1080), hdr_format: "HDR10" }],
			},
			false,
			true,
		],
		["AC-3", { audio_tracks: [sound("ac3")] }, false, true],
		["DTS", { audio_tracks: [sound("dts")] }, false, false],
		["silent", { audio_tracks: [] }, true, true],
		[
			"AAC it does not start on",
			{ audio_tracks: [sound("aac", false), sound("dts")] },
			false,
			false,
		],
		[
			"no default, AAC first",
			{ audio_tracks: [sound("aac", false), sound("dts", false)] },
			true,
			true,
		],
		["Matroska", { container_format: MATROSKA }, false, false],
		[
			"WebM",
			{
				container_format: MATROSKA,
				video_tracks: [video("vp8", 1280, 720)],
				audio_tracks: [sound("vorbis")],
			},
			true,
			false,
		],
		[
			"WebM's picture with another's sound",
			{
				container_format: MATROSKA,
				video_tracks: [video("vp8", 1280, 720)],
			},
			false,
			false,
		],
		["no picture", { video_tracks: [] }, false, false],
		["a disc", { disc_structure: "dvd" }, false, false],
	])("is one its kind plays: %s", (_, overrides, onCast, overAirPlay) => {
		const source = mp4(overrides);
		const isPlayed = (receiver: Receiver) =>
			receiverSource([source], null, receiver) !== null;
		expect(isPlayed("cast")).toBe(onCast);
		expect(isPlayed("airplay")).toBe(overAirPlay);
	});

	it("is the one playing, where it plays there too", () => {
		const remux = mp4({ file_id: "remux", container_format: MATROSKA });
		const second = mp4({
			file_id: "second",
			parts: ["second", "second-2"].map((file_id, i) => ({
				file_id,
				part_number: i + 1,
				size_bytes: 1,
				duration_secs: 1,
				subtitle_tracks: [],
				stream_url: "",
				download_url: "",
			})),
		});
		const sources = [remux, mp4({ file_id: "first" }), second];
		const chosen = (current: string, from = sources) =>
			receiverSource(from, current, "cast")?.file_id;
		expect(chosen("second")).toBe("second");
		expect(chosen("second-2")).toBe("second");
		expect(chosen("remux")).toBe("first");
		expect(chosen("remux", [remux])).toBeUndefined();
	});
});

describe("a grant", () => {
	const HOUR = 3_600_000;
	it.each([
		// Four hours, held to the longest.
		[4 * HOUR, 12_600_000],
		[3 * HOUR, 10_200_000],
		[HOUR, 3_000_000],
		// Expired by this clock, and years away by it.
		[-HOUR, 300_000],
		[Number.MAX_SAFE_INTEGER, 12_600_000],
	])("with %d ms left is replaced after %d", (left, delay) => {
		expect(grantRenewalDelayMs(left, 0)).toBe(delay);
	});
});

it("keeps a title from adding lines to a playlist", () => {
	const text = playlist([
		{
			title: "One\r\nhttps://elsewhere.example/",
			url: "https://beam/a",
			durationSecs: 60.4,
		},
		{ title: "Two", url: "https://beam/b", durationSecs: -1 },
	]);
	expect(text.split("\n").filter((line) => !line.startsWith("#"))).toEqual([
		"https://beam/a",
		"https://beam/b",
		"",
	]);
});

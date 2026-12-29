import { describe, expect, it } from "vitest";
import {
	type PlaybackStatsInput,
	playbackStats,
	type StatsElement,
	statsReport,
} from "@/lib/playbackStats";
import * as factory from "@/test/factories";

const playing: PlaybackStatsInput = {
	delivery: "browser",
	source: factory.mediaSource({
		video_tracks: [
			{
				index: 0,
				codec: "hevc",
				width: 3840,
				height: 2160,
				frame_rate: 24_000 / 1001,
				bit_rate: null,
				hdr_format: "HDR10",
			},
		],
		audio_tracks: [
			{
				index: 1,
				codec: "dts",
				channels: 6,
				sample_rate: 44_100,
				is_default: true,
				is_forced: false,
			},
		],
	}),
	partIndex: 0,
	part: { size_bytes: 3_000_000_000, duration_secs: 1000 },
	audioIndex: 0,
	isAudioDecodedHere: false,
	stalls: { count: 0, totalMs: 0, causes: {} },
};

function element(ranges: [number, number][] = []): StatsElement {
	return {
		currentTime: 100,
		playbackRate: 1.25,
		buffered: {
			length: ranges.length,
			start: (i) => ranges[i][0],
			end: (i) => ranges[i][1],
		},
		videoWidth: 1920,
		videoHeight: 1080,
		clientWidth: 640,
		clientHeight: 360,
		getVideoPlaybackQuality: () => ({
			creationTime: 0,
			corruptedVideoFrames: 0,
			droppedVideoFrames: 3,
			totalVideoFrames: 2400,
		}),
	};
}

function stats(
	changes: Partial<PlaybackStatsInput> = {},
	video: StatsElement | null = element(),
	transfer: Parameters<typeof playbackStats>[2] = null,
): Record<string, string> {
	const rows = playbackStats({ ...playing, ...changes }, video, transfer, 2);
	return Object.fromEntries(rows.map(({ label, value }) => [label, value]));
}

describe("playbackStats", () => {
	it("tells what the file holds from what the element makes of it", () => {
		expect(stats()).toMatchObject({
			Container: "MP4",
			Video: "HEVC · 3840x2160 · 23.976 fps · HDR10",
			Audio: "DTS · 6 ch · 44.1 kHz",
			"Average bit rate": "24.0 Mbps",
			Picture: "1920x1080 in 1280x720",
			"Dropped frames": "3 of 2400",
			Speed: "1.25x",
			Position: "1:40",
		});
	});

	it.each<[string, [number, number][], string]>([
		[
			"the stretch playback is in",
			[
				[0, 50],
				[90, 130.5],
				[200, 300],
			],
			"30.5 s",
		],
		["nothing where playback is outside every stretch", [[200, 300]], "0.0 s"],
	])("counts as buffered %s", (_, ranges, expected) => {
		expect(stats({}, element(ranges)).Buffer).toBe(expected);
	});

	it("leaves out what nobody knows", () => {
		const { getVideoPlaybackQuality: _, ...older } = element();
		const known = stats(
			{ part: { size_bytes: 1, duration_secs: null }, audioIndex: null },
			{ ...older, videoWidth: 0, videoHeight: 0 },
		);
		for (const label of [
			"Average bit rate",
			"Audio",
			"Picture",
			"Dropped frames",
			"Connection",
		]) {
			expect(known).not.toHaveProperty([label]);
		}
	});

	it("does not describe a later part by the first one's tracks", () => {
		const later = stats({ partIndex: 1 });
		expect(later).not.toHaveProperty("Video");
		expect(later).not.toHaveProperty("Audio");
	});

	it("says nothing of this device's picture while another plays", () => {
		const cast = stats({ delivery: "cast" });
		expect(cast).not.toHaveProperty("Dropped frames");
		expect(cast).not.toHaveProperty("Buffer");
		expect(cast).toHaveProperty("Position");
	});

	it("reports the connection, the stalls and sound decoded here", () => {
		expect(
			stats(
				{
					isAudioDecodedHere: true,
					stalls: {
						count: 3,
						totalMs: 3400,
						causes: { slow_link: 2, decoder: 1 },
					},
				},
				element(),
				{ bitsPerSecond: 45_200_000 },
			),
		).toMatchObject({
			Audio: "DTS · 6 ch · 44.1 kHz · decoded by Beam",
			Connection: "45.2 Mbps",
			Stalls: "3 (3.4 s): slow connection 2, slow device 1",
		});
	});
});

describe("statsReport", () => {
	it("puts a row on each line", () => {
		const rows = [
			{ label: "Video", value: "HEVC" },
			{ label: "Speed", value: "1x" },
		];
		expect(statsReport(rows).split("\n").slice(1)).toEqual([
			"Video: HEVC",
			"Speed: 1x",
		]);
	});
});

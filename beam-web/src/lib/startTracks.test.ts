import { describe, expect, it } from "vitest";
import type { components } from "@/api.gen";
import {
	embeddedTextTracks,
	enableAudioTrack,
	enabledAudioTrack,
	imageSubtitles,
	refusedSubtitles,
	sidecarTextTracks,
	subtitleLabel,
	unofferedSubtitles,
} from "./startTracks";

type SubtitleTrack = components["schemas"]["SubtitleTrack"];

function track(overrides: Partial<SubtitleTrack> = {}): SubtitleTrack {
	return {
		origin: "sidecar",
		index: null,
		sidecar_id: "s1",
		codec: "subrip",
		language: "eng",
		title: "English",
		is_default: false,
		is_forced: false,
		is_hearing_impaired: false,
		is_text: true,
		url: "/v1/files/f/subtitles/s1",
		webvtt_url: null,
		...overrides,
	};
}

const absolute = (path: string) => `https://beam.test${path}`;

describe("sidecarTextTracks", () => {
	it("marks the track the server names, counting the file's own streams", () => {
		const tracks = [
			track({ origin: "embedded", index: 2, sidecar_id: null, url: null }),
			track({ sidecar_id: "s1" }),
			track({ sidecar_id: "s2", url: "/v1/files/f/subtitles/s2" }),
		];

		const loaded = sidecarTextTracks(tracks, 2, absolute);

		expect(loaded.map((t) => [t.id, t.isDefault])).toEqual([
			["s1", false],
			["s2", true],
		]);
	});

	it("marks nothing when the server names no track, or an embedded one", () => {
		const tracks = [
			track({ origin: "embedded", index: 2, sidecar_id: null, url: null }),
			track(),
		];

		expect(sidecarTextTracks(tracks, null, absolute)[0].isDefault).toBe(false);
		expect(sidecarTextTracks(tracks, 0, absolute)[0].isDefault).toBe(false);
	});

	it.each([
		[
			"its WebVTT conversion where the server offers one",
			track({ webvtt_url: "/v1/files/f/subtitles/s1/webvtt" }),
			{ src: "https://beam.test/v1/files/f/subtitles/s1/webvtt", type: "vtt" },
		],
		[
			"a SubRip file as stored",
			track(),
			{ src: "https://beam.test/v1/files/f/subtitles/s1", type: "srt" },
		],
		[
			"an ASS file as stored",
			track({ codec: "ass" }),
			{ src: "https://beam.test/v1/files/f/subtitles/s1", type: "ass" },
		],
	])("loads %s", (_, input, expected) => {
		expect(sidecarTextTracks([input], null, absolute)[0]).toMatchObject(
			expected,
		);
	});

	it("leaves out a file the player cannot render", () => {
		expect(
			sidecarTextTracks(
				[track({ codec: "hdmv_pgs_subtitle", is_text: false })],
				0,
				absolute,
			),
		).toEqual([]);
	});
});

describe("subtitles inside the file", () => {
	const inFile = { origin: "embedded" as const, sidecar_id: null, url: null };
	const tracks = [
		track({
			...inFile,
			codec: "hdmv_pgs_subtitle",
			title: null,
			language: "eng",
			is_text: false,
		}),
		track({ ...inFile, codec: "ass", title: "Signs", language: "eng" }),
		track(),
		track({ ...inFile, codec: "subrip", title: "Deutsch", language: "ger" }),
	];

	it("offers each by its place among all the file's own", () => {
		expect(embeddedTextTracks(tracks, 3, "file", new Map(), true)).toEqual([
			{
				id: "file/0",
				label: "English",
				language: "eng",
				isDefault: false,
				subtitleIndex: 0,
				drawn: "pgs",
			},
			{
				id: "file/1",
				label: "Signs",
				language: "eng",
				isDefault: false,
				subtitleIndex: 1,
				drawn: "ass",
			},
			{
				id: "file/2",
				label: "Deutsch",
				language: "ger",
				isDefault: true,
				subtitleIndex: 2,
				drawn: null,
			},
		]);
	});

	it("offers styled ones as text and no pictures where nothing can be drawn", () => {
		const offered = embeddedTextTracks(tracks, 3, "file", new Map(), false);
		expect(offered.map(({ id, drawn }) => [id, drawn])).toEqual([
			["file/1", null],
			["file/2", null],
		]);
	});

	it("names the ones there is nothing to be had of, in place of offering them", () => {
		const refused = new Map([
			[0, "it could not be drawn"],
			[2, "its frames are stored compressed"],
		]);
		expect(
			embeddedTextTracks(tracks, 3, "file", refused, true).map(({ id }) => id),
		).toEqual(["file/1"]);
		expect(refusedSubtitles(tracks, refused, true)).toEqual([
			"English (it could not be drawn)",
			"Deutsch (its frames are stored compressed)",
		]);
	});

	it("names the pictures that cannot be shown", () => {
		expect(imageSubtitles(tracks, false)).toEqual(["English (PGS)"]);
		const dvb = track({ ...inFile, codec: "dvb_subtitle", is_text: false });
		expect(imageSubtitles([...tracks, dvb], true)).toEqual(["English (DVB)"]);
	});
});

describe("unofferedSubtitles", () => {
	const inFile = { origin: "embedded" as const, sidecar_id: null, url: null };
	const pgs = { codec: "hdmv_pgs_subtitle", is_text: false };
	const tracks = [
		track({ ...inFile, title: "SubRip" }),
		track({ ...inFile, title: "Styled", codec: "ass" }),
		track({ ...inFile, title: "MP4", codec: "mov_text" }),
		track({ ...inFile, title: "Pictures", ...pgs }),
		track({ title: "File" }),
		track({ title: "Picture file", ...pgs }),
	];

	it.each([
		{ isRepackaged: false, canDraw: false },
		{ isRepackaged: true, canDraw: false },
		{ isRepackaged: true, canDraw: true },
	])(
		"leaves every track offered or named, and none both: %o",
		({ isRepackaged, canDraw }) => {
			const offered = [
				...(isRepackaged
					? embeddedTextTracks(tracks, null, "file", new Map(), canDraw)
					: []),
				...sidecarTextTracks(tracks, null, absolute),
			].map(({ label }) => label);
			const named = [
				...imageSubtitles(tracks, canDraw),
				...unofferedSubtitles(tracks, isRepackaged, canDraw, []),
			].map((name) => name.replace(/ \(.*\)$/, ""));

			expect([...offered, ...named].sort()).toEqual(
				tracks.map(({ title }) => title).sort(),
			);
		},
	);

	it("says which format each is in", () => {
		expect(unofferedSubtitles(tracks, false, false, [])).toEqual([
			"SubRip (SubRip)",
			"Styled (ASS)",
			"MP4 (MP4 text)",
			"Picture file (PGS)",
		]);
	});

	it.each([
		{ native: ["en-US"], named: ["Commentary", "Deutsch", "Unknown"] },
		{ native: ["en", "en"], named: ["Deutsch", "Unknown"] },
		{ native: ["und", "de"], named: ["Main", "Commentary"] },
		{ native: ["", "fr"], named: ["Main", "Commentary", "Deutsch"] },
	])(
		"does not name what the browser offers itself: $native",
		({ native, named }) => {
			const inMp4 = { ...inFile, codec: "mov_text" };
			const names = unofferedSubtitles(
				[
					track({ ...inMp4, title: "Main" }),
					track({ ...inMp4, title: "Commentary" }),
					track({ ...inMp4, title: "Deutsch", language: "ger" }),
					track({ ...inMp4, title: "Unknown", language: null }),
				],
				false,
				false,
				native.map((language) => ({ language })),
			);
			expect(names).toEqual(named.map((name) => `${name} (MP4 text)`));
		},
	);
});

describe("subtitleLabel", () => {
	it("says forced and SDH beside the track's own title", () => {
		expect(
			subtitleLabel(
				track({ title: "Signs", is_forced: true, is_hearing_impaired: true }),
			),
		).toBe("Signs (Forced, SDH)");
		expect(subtitleLabel(track({ title: null, language: null }))).toBe(
			"Subtitles",
		);
		expect(
			subtitleLabel(track({ title: null, language: null, is_forced: true })),
		).toBe("Forced");
	});
});

describe("enabledAudioTrack", () => {
	it("names the track playing, where the browser says", () => {
		expect(enabledAudioTrack([{ enabled: false }, { enabled: true }])).toBe(1);
		expect(enabledAudioTrack([{ enabled: false }])).toBeNull();
		expect(enabledAudioTrack(undefined)).toBeNull();
	});
});

describe("enableAudioTrack", () => {
	function list(count: number) {
		return Array.from({ length: count }, (_, i) => ({ enabled: i === 0 }));
	}

	it("enables the named track alone", () => {
		const tracks = list(3);

		expect(enableAudioTrack(tracks, 2)).toBe(true);
		expect(tracks.map((t) => t.enabled)).toEqual([false, false, true]);
	});

	it("keeps the browser's choice without the list or with an index it lacks", () => {
		const tracks = list(2);

		expect(enableAudioTrack(undefined, 1)).toBe(false);
		expect(enableAudioTrack(tracks, 2)).toBe(false);
		expect(enableAudioTrack(tracks, null)).toBe(false);
		expect(tracks.map((t) => t.enabled)).toEqual([true, false]);
	});
});

import { describe, expect, it, vi } from "vitest";
import type { components } from "@/api.gen";
import * as factory from "@/test/factories";
import {
	audioChoices,
	browserTypeSupport,
	chooseSource,
	type DecodingCapabilities,
	type DecodingQuality,
	decodingConfiguration,
	decodingQualities,
	downgradeMessage,
	judgeSource,
	type MediaTypeSupport,
	selectDowngrade,
	softwareDecodeDetail,
	startAudio,
} from "./playback-capability";

type MediaSource = components["schemas"]["MediaSource"];
type AudioTrack = components["schemas"]["AudioTrack"];

/** A browser that opens `containers` and decodes codec strings starting with
 * any of `codecs`, recording every type it was asked about. */
function browser(containers: string[], codecs: string[]) {
	const asked: string[] = [];
	const canPlay: MediaTypeSupport = (type) => {
		asked.push(type);
		const [mime, params = ""] = type.split(";");
		const listed =
			/codecs="([^"]*)"/
				.exec(params)?.[1]
				.split(",")
				.map((c) => c.trim()) ?? [];
		return (
			containers.includes(mime.trim()) &&
			listed.every((c) => codecs.some((prefix) => c.startsWith(prefix)))
		);
	};
	return { canPlay, asked };
}

const chrome = browser(
	["video/mp4", "video/webm"],
	["avc1", "hvc1", "vp09", "av01", "mp4a", "opus", "flac"],
);

function audio(codec: string): AudioTrack {
	return {
		index: 1,
		codec,
		language: null,
		title: null,
		channels: 2,
		channel_layout: null,
		sample_rate: null,
		bit_rate: null,
		is_default: false,
		is_forced: false,
	};
}

function src(
	fileId: string,
	{
		container = "mov,mp4,m4a,3gp,3g2,mj2",
		video = "h264" as string | null,
		height = 1080,
		hdr = null as string | null,
		audioCodecs = ["aac"],
		frameRate = null as number | null,
		bitRate = null as number | null,
		...overrides
	}: {
		container?: string | null;
		video?: string | null;
		height?: number;
		hdr?: string | null;
		audioCodecs?: string[];
		frameRate?: number | null;
		bitRate?: number | null;
	} & Partial<MediaSource> = {},
): MediaSource {
	return factory.mediaSource({
		file_id: fileId,
		container_format: container,
		video_tracks: video
			? [
					{
						index: 0,
						codec: video,
						width: height * 2,
						height,
						frame_rate: frameRate,
						bit_rate: bitRate,
						hdr_format: hdr,
					},
				]
			: [],
		audio_tracks: audioCodecs.map(audio),
		...overrides,
	});
}

describe("judgeSource", () => {
	it.each([
		["MP4 H.264/AAC", src("a"), "video/mp4"],
		[
			"Matroska with only WebM codecs, asked about as WebM",
			src("a", {
				container: "matroska,webm",
				video: "vp9",
				audioCodecs: ["opus"],
			}),
			"video/webm",
		],
		["no audio track at all", src("a", { audioCodecs: [] }), "video/mp4"],
		[
			"one decodable track among undecodable ones",
			src("a", { audioCodecs: ["dts", "truehd", "aac"] }),
			"video/mp4",
		],
	])("plays %s", (_, source, mimeType) => {
		expect(judgeSource(source, chrome.canPlay)).toMatchObject({
			playable: true,
			mimeType,
		});
	});

	it("names the codec strings and the audio track the browser accepted", () => {
		const verdict = judgeSource(
			src("a", { audioCodecs: ["dts", "aac"] }),
			chrome.canPlay,
		);
		expect(verdict).toMatchObject({
			playable: true,
			videoCodec: "avc1.640033",
			audio: { codec: "mp4a.40.2", track: { codec: "aac" } },
		});
		expect(
			judgeSource(src("b", { audioCodecs: [] }), chrome.canPlay),
		).toMatchObject({ playable: true, audio: null });
	});

	it.each([
		[
			"a DVD folder rip, whatever its codecs",
			src("a", { disc_structure: "dvd" }),
			"disc_structure",
			/DVD folder rip/,
		],
		[
			"a Blu-ray folder rip",
			src("a", { disc_structure: "blu_ray" }),
			"disc_structure",
			/Blu-ray folder rip, whose M2TS files/,
		],
		[
			"a transport stream",
			src("a", { container: "mpegts" }),
			"transport_stream",
			/MPEG transport streams/,
		],
		[
			"a container FFmpeg names that no table knows",
			src("a", { container: "flv" }),
			"container_unsupported",
			/cannot open FLV files/,
		],
		[
			"Matroska carrying H.264, which this browser refuses as Matroska",
			src("a", { container: "matroska,webm" }),
			"container_unsupported",
			/cannot open MKV files/,
		],
		[
			"Matroska whose WebM video becomes Matroska with its AAC audio",
			src("a", { container: "matroska,webm", video: "vp9" }),
			"container_unsupported",
			/cannot open MKV files/,
		],
		[
			"a file with no video stream",
			src("a", { video: null }),
			"no_video_stream",
			/no video stream/,
		],
		[
			"a codec with no codec string",
			src("a", { video: "mpeg2video" }),
			"video_codec_unsupported",
			/cannot decode MPEG2VIDEO video/,
		],
		[
			"a codec the browser has no decoder for",
			src("a", { video: "vp8" }),
			"video_codec_unsupported",
			/cannot decode VP8 video/,
		],
		[
			"only undecodable audio",
			src("a", { audioCodecs: ["dts", "truehd", "dts"] }),
			"audio_codec_unsupported",
			/this file's audio \(DTS, TRUEHD\)/,
		],
	])("rejects %s", (_, source, reason, detail) => {
		const verdict = judgeSource(source, chrome.canPlay);
		expect(verdict.playable).toBe(false);
		if (verdict.playable) return;
		expect(verdict.reason).toBe(reason);
		expect(verdict.detail).toMatch(detail);
	});

	it("asks for the 10-bit profile when the stream is HDR", () => {
		const { canPlay, asked } = browser(["video/mp4"], ["hvc1.1", "mp4a"]);
		const verdict = judgeSource(
			src("a", { video: "hevc", hdr: "HDR10" }),
			canPlay,
		);
		expect(verdict).toMatchObject({ reason: "video_codec_unsupported" });
		expect(asked.some((t) => t.includes("hvc1.2"))).toBe(true);
	});

	it("never asks the browser about a disc or a transport stream", () => {
		const { canPlay, asked } = browser(["video/mp4"], ["avc1", "mp4a"]);
		judgeSource(src("a", { disc_structure: "blu_ray" }), canPlay);
		judgeSource(src("b", { container: "mpegts" }), canPlay);
		expect(asked).toEqual([]);
	});

	it("falls back to the MIME type when no container format was probed", () => {
		expect(
			judgeSource(
				src("a", { container: null, mime_type: "video/webm", video: "vp9" }),
				browser(["video/webm"], ["vp09", "mp4a"]).canPlay,
			),
		).toMatchObject({ playable: false, reason: "container_unsupported" });
		expect(
			judgeSource(
				src("a", {
					container: null,
					mime_type: "video/webm",
					video: "vp9",
					audioCodecs: ["opus"],
				}),
				browser(["video/webm"], ["vp09", "opus"]).canPlay,
			),
		).toMatchObject({ playable: true, mimeType: "video/webm" });
	});
});

describe("judgeSource for a file the browser could be given repackaged", () => {
	/** `chrome`, which also takes these codecs through a page's own media. */
	function repackaging(codecs: string[]): MediaTypeSupport {
		const { canPlay } = browser(["video/mp4", "audio/mp4"], codecs);
		return Object.assign((type: string) => chrome.canPlay(type), {
			repackaged: canPlay,
		});
	}
	const canPlay = repackaging(["avc1", "vp09", "mp4a", "opus"]);
	const mkv = "matroska,webm";

	it("plays a Matroska file the browser cannot open as the MP4 it becomes", () => {
		const verdict = judgeSource(
			src("a", { container: mkv, audioCodecs: ["dts", "aac"] }),
			canPlay,
		);
		expect(verdict).toMatchObject({
			playable: true,
			isRepackaged: true,
			mimeType: "video/mp4",
			audio: { track: { codec: "aac" }, codec: "mp4a.40.2" },
		});
	});

	it("leaves a file the browser opens itself to the browser", () => {
		const webm = src("a", {
			container: mkv,
			video: "vp9",
			audioCodecs: ["opus"],
		});
		const verdict = judgeSource(webm, canPlay);
		expect(verdict).toMatchObject({ playable: true, mimeType: "video/webm" });
		expect(verdict).not.toHaveProperty("isRepackaged");
	});

	it.each([
		[
			"video no browser part decodes",
			{ video: "vc1" },
			"video_codec_unsupported",
		],
		[
			"video MP4 has no place for here",
			{ video: "vp8" },
			"video_codec_unsupported",
		],
		[
			"audio in no format it decodes",
			{ audioCodecs: ["dts", "truehd"] },
			"audio_codec_unsupported",
		],
	])("names %s rather than the container", (_, overrides, reason) => {
		const verdict = judgeSource(
			src("a", { container: mkv, ...overrides }),
			canPlay,
		);
		expect(verdict).toMatchObject({ playable: false, reason });
	});

	it("repackages nothing but Matroska", () => {
		for (const container of ["avi", "mpegts"]) {
			const verdict = judgeSource(src("a", { container }), canPlay);
			expect(verdict.playable).toBe(false);
		}
	});

	it("asks how well it decodes as media a page supplies", () => {
		const source = src("a", {
			container: mkv,
			frameRate: 24,
			bitRate: 5_000_000,
		});
		const asked = decodingConfiguration(source, judgeSource(source, canPlay));
		expect(asked?.type).toBe("media-source");
		expect(asked?.video?.contentType).toMatch(/^video\/mp4; codecs="avc1/);
	});

	it("decodes DTS and AC-3 for a browser that takes FLAC, after its own", () => {
		const withFlac = repackaging(["avc1", "mp4a", "flac"]);
		const judged = (...audioCodecs: string[]) =>
			judgeSource(src("a", { container: mkv, audioCodecs }), withFlac);
		for (const codec of ["dts", "ac3"]) {
			expect(judged("truehd", codec)).toMatchObject({
				playable: true,
				audio: { track: { codec }, codec: "flac" },
			});
			expect(judged(codec, "aac")).toMatchObject({
				audio: { track: { codec: "aac" }, codec: "mp4a.40.2" },
			});
		}
		for (const codec of ["truehd", "eac3"]) {
			expect(judged(codec)).toMatchObject({ playable: false });
		}
		const choices = audioChoices(
			src("a", { container: mkv, audioCodecs: ["dts", "aac"] }),
			withFlac,
			new Map(),
		);
		expect(choices.map((it) => [it.problem, it.isDecodedHere])).toEqual([
			[null, true],
			[null, false],
		]);
	});

	it("lists every audio track, each refused one with its reason", () => {
		const choices = audioChoices(
			src("a", { container: mkv, audioCodecs: ["truehd", "aac", "aac"] }),
			canPlay,
			new Map([[2, "its frames are stored encrypted"]]),
		);
		expect(choices.map(({ problem }) => problem)).toEqual([
			"this browser cannot decode TRUEHD",
			null,
			"its frames are stored encrypted",
		]);
	});
});

describe("startAudio", () => {
	const choice = (
		index: number,
		language: string | null,
		{
			title = null as string | null,
			problem = null as string | null,
			isDecodedHere = false,
		} = {},
	) => ({
		track: { ...audio("aac"), index, language, title },
		problem,
		isDecodedHere,
	});
	const decoded = { isDecodedHere: true };
	const refused = { problem: "no" };

	it("starts on the track the server named, or the nearest that plays", () => {
		const jpn = choice(3, "jpn");
		const choices = [choice(1, "eng"), choice(2, "jpn", refused), jpn];
		expect(startAudio(choices, 0, null)).toBe(0);
		expect(startAudio(choices, 1, null)).toBe(2);
		expect(startAudio([choice(1, "eng"), choices[1]], 1, null)).toBe(0);
		expect(startAudio([choice(1, "eng", refused)], 0, null)).toBeNull();
	});

	it("follows the viewer's pick into a file with other tracks", () => {
		const pick = choice(2, "eng", { title: "Commentary" }).track;
		const choices = [
			choice(1, "jpn"),
			choice(2, "eng"),
			choice(3, "eng", { title: "Commentary" }),
		];
		expect(startAudio(choices, 0, pick)).toBe(2);
		expect(startAudio(choices.slice(0, 2), 0, pick)).toBe(1);
		expect(startAudio(choices.slice(0, 1), 0, pick)).toBe(0);
	});

	it("prefers what the browser decodes, in the language and to the picture", () => {
		const dts = choice(1, "eng", decoded);
		expect(startAudio([dts, choice(2, "eng")], 0, null)).toBe(1);
		expect(startAudio([dts, choice(2, "fra")], 0, null)).toBe(0);
		const talk = choice(2, "eng", { title: "Director's Commentary" });
		expect(startAudio([dts, talk], 0, null)).toBe(0);
		expect(startAudio([dts, talk], 1, null)).toBe(1);
		// With nothing to go by, and with the viewer's word.
		expect(startAudio([dts, choice(2, "fra")], null, null)).toBe(1);
		expect(startAudio([dts, choice(2, "eng")], 1, dts.track)).toBe(0);
	});

	it("tells tracks apart that are named alike", () => {
		const choices = [choice(1, null), choice(2, null)];
		expect(startAudio(choices, 0, choices[1].track)).toBe(1);
	});
});

describe("chooseSource", () => {
	const sources = [
		src("4k-vp8", { video: "vp8", height: 2160 }),
		src("hd", { height: 1080 }),
		src("sd", { height: 480 }),
	];

	it("chooses the first playable source in the server's order", () => {
		const choice = chooseSource(sources, chrome.canPlay, null);
		expect(choice.chosen?.file_id).toBe("hd");
		expect(choice.verdicts.get("4k-vp8")?.playable).toBe(false);
		expect([...choice.verdicts.keys()]).toEqual(["4k-vp8", "hd", "sd"]);
	});

	it("honours a request for a playable source", () => {
		expect(chooseSource(sources, chrome.canPlay, "sd").chosen?.file_id).toBe(
			"sd",
		);
	});

	it("honours a request naming a later part of a source", () => {
		const parted = src("cd1", {
			parts: [
				{
					file_id: "cd1",
					part_number: 1,
					size_bytes: 1,
					subtitle_tracks: [],
					stream_url: "/v1/files/cd1/stream",
					download_url: "/v1/files/cd1/download",
				},
				{
					file_id: "cd2",
					part_number: 2,
					size_bytes: 1,
					subtitle_tracks: [],
					stream_url: "/v1/files/cd2/stream",
					download_url: "/v1/files/cd2/download",
				},
			],
		});
		expect(
			chooseSource([...sources, parted], chrome.canPlay, "cd2").chosen?.file_id,
		).toBe("cd1");
	});

	it.each([
		["an unplayable source", "4k-vp8"],
		["a file no source holds", "gone"],
	])("falls back to the best playable source for %s", (_, requested) => {
		expect(
			chooseSource(sources, chrome.canPlay, requested).chosen?.file_id,
		).toBe("hd");
	});

	it("chooses nothing when nothing plays, keeping every reason", () => {
		const discs = [
			src("dvd", { disc_structure: "dvd" }),
			src("bd", { disc_structure: "blu_ray" }),
		];
		const choice = chooseSource(discs, chrome.canPlay, null);
		expect(choice.chosen).toBeNull();
		expect(choice.verdicts.size).toBe(2);
	});
});

describe("chooseSource with the link's speed", () => {
	/** An hour at `mbps`, which needs a quarter more. */
	const rated = (id: string, height: number, mbps: number) =>
		src(id, {
			height,
			duration_secs: 3_600,
			size_bytes: (mbps * 1_000_000 * 3_600) / 8,
		});
	const sources = [rated("uhd", 2160, 40), rated("hd", 1080, 8)];
	sources.push(rated("sd", 480, 2));
	const smooth = { smooth: true, powerEfficient: true };

	it.each([
		["everything when it is not known", null, null, "uhd"],
		["the best it just carries", 50, null, "uhd"],
		["the best it carries", 49.9, null, "hd"],
		["the lightest when it carries none", 1, null, "sd"],
		["the file asked for, when it carries that", 49.9, "sd", "sd"],
		["another than asked for, when it does not", 49.9, "uhd", "hd"],
	])("chooses from %s", (_, mbps, requested, expected) => {
		const linkBps = mbps && mbps * 1_000_000;
		const { chosen } = chooseSource(
			sources,
			chrome.canPlay,
			requested,
			new Map(),
			linkBps,
		);
		expect(chosen?.file_id).toBe(expected);
	});

	it("puts what it carries before what decodes well", () => {
		const choose = (id: string) =>
			chooseSource(
				sources,
				chrome.canPlay,
				null,
				new Map([[id, smooth]]),
				10_000_000,
			).chosen?.file_id;
		expect(choose("uhd")).toBe("hd");
		expect(choose("sd")).toBe("sd");
	});

	it("takes a version whose needs are unknown to fit", () => {
		const unknown = src("unknown", { duration_secs: null });
		const { chosen } = chooseSource(
			[rated("uhd", 2160, 40), unknown],
			chrome.canPlay,
			null,
			new Map(),
			10_000_000,
		);
		expect(chosen?.file_id).toBe("unknown");
	});
});

describe("browserTypeSupport", () => {
	const type = 'video/mp4; codecs="avc1.640033"';

	it.each([
		["probably", false, true],
		["maybe", false, true],
		["", true, true],
		["", false, false],
	] as const)(
		"canPlayType %j with MediaSource answering %s plays: %s",
		(answer, mseAnswer, expected) => {
			const video = { canPlayType: vi.fn(() => answer) };
			const mse = { isTypeSupported: vi.fn(() => mseAnswer) };
			expect(browserTypeSupport(video, mse)(type)).toBe(expected);
			expect(video.canPlayType).toHaveBeenCalledWith(type);
		},
	);

	it("offers repackaging only where a page can do all of it", () => {
		const video = { canPlayType: () => "" as const };
		const mse = { isTypeSupported: (type: string) => type === "video/mp4" };
		expect(browserTypeSupport(video, mse).repackaged).toBeUndefined();

		vi.stubGlobal("Worker", class {});
		const { repackaged } = browserTypeSupport(video, mse);
		expect(repackaged?.("video/mp4")).toBe(true);
		expect(repackaged?.("video/webm")).toBe(false);
		vi.unstubAllGlobals();
	});

	it("relies on canPlayType alone where MediaSource does not exist", () => {
		const video = { canPlayType: () => "" as const };
		expect(browserTypeSupport(video, undefined)(type)).toBe(false);
	});
});

const efficient: DecodingQuality = { smooth: true, powerEfficient: true };
const software: DecodingQuality = { smooth: false, powerEfficient: false };

describe("chooseSource with decoding qualities", () => {
	const sources = [
		src("4k", { height: 2160 }),
		src("hd", { height: 1080 }),
		src("sd", { height: 480 }),
	];

	it("prefers the first source that decodes smoothly and efficiently", () => {
		const choice = chooseSource(
			sources,
			chrome.canPlay,
			null,
			new Map([
				["4k", software],
				["hd", efficient],
				["sd", efficient],
			]),
		);
		expect(choice.chosen?.file_id).toBe("hd");
		expect(choice.quality).toEqual(efficient);
	});

	it.each([
		["smooth but not power-efficient", { smooth: true, powerEfficient: false }],
		["power-efficient but not smooth", { smooth: false, powerEfficient: true }],
	])("does not prefer a source that is only %s", (_, partial) => {
		const choice = chooseSource(
			sources,
			chrome.canPlay,
			null,
			new Map([
				["4k", partial],
				["hd", efficient],
			]),
		);
		expect(choice.chosen?.file_id).toBe("hd");
	});

	it("keeps the server's first playable source when none decodes efficiently", () => {
		const choice = chooseSource(
			sources,
			chrome.canPlay,
			null,
			new Map([
				["4k", software],
				["hd", software],
			]),
		);
		expect(choice.chosen?.file_id).toBe("4k");
		expect(choice.quality).toEqual(software);
	});

	it("rejects nothing on these flags: every verdict stays playable", () => {
		const choice = chooseSource(
			sources,
			chrome.canPlay,
			null,
			new Map(sources.map((s) => [s.file_id, software])),
		);
		for (const verdict of choice.verdicts.values()) {
			expect(verdict.playable).toBe(true);
		}
	});

	it("never prefers an efficient source the browser cannot play", () => {
		const choice = chooseSource(
			[src("vp8", { video: "vp8" }), ...sources],
			chrome.canPlay,
			null,
			new Map([
				["vp8", efficient],
				["4k", software],
				["hd", efficient],
			]),
		);
		expect(choice.chosen?.file_id).toBe("hd");
	});

	it("honours a requested source whatever its quality", () => {
		const choice = chooseSource(
			sources,
			chrome.canPlay,
			"4k",
			new Map([
				["4k", software],
				["hd", efficient],
			]),
		);
		expect(choice.chosen?.file_id).toBe("4k");
		expect(choice.quality).toEqual(software);
	});

	it("reports no quality for a source the browser was not asked about", () => {
		expect(
			chooseSource(sources, chrome.canPlay, null, new Map()).quality,
		).toBeNull();
	});
});

describe("decodingConfiguration", () => {
	function playable(source: MediaSource) {
		return judgeSource(source, chrome.canPlay);
	}

	it("asks about the accepted video and audio types with the probed figures", () => {
		const source = src("a", {
			height: 1080,
			frameRate: 23.976,
			bitRate: 8_000_000,
			audio_tracks: [
				{
					...audio("aac"),
					channels: 6,
					bit_rate: 384_000,
					sample_rate: 48_000,
				},
			],
		});
		expect(decodingConfiguration(source, playable(source))).toEqual({
			type: "file",
			video: {
				contentType: 'video/mp4; codecs="avc1.640033"',
				width: 2160,
				height: 1080,
				bitrate: 8_000_000,
				framerate: 23.976,
			},
			audio: {
				contentType: 'audio/mp4; codecs="mp4a.40.2"',
				channels: "6",
				bitrate: 384_000,
				samplerate: 48_000,
			},
		});
	});

	it("falls back to the file's average bit rate, and omits unknown audio figures", () => {
		const source = src("a", {
			frameRate: 25,
			size_bytes: 1_000_000,
			duration_secs: 8,
			audio_tracks: [{ ...audio("opus"), channels: 0 }],
			container_format: "matroska,webm",
			video_tracks: [
				{
					index: 0,
					codec: "vp9",
					width: 1920,
					height: 1080,
					frame_rate: 25,
					bit_rate: null,
					hdr_format: null,
				},
			],
		});
		const configuration = decodingConfiguration(source, playable(source));
		expect(configuration?.video?.bitrate).toBe(1_000_000);
		expect(configuration?.audio).toEqual({
			contentType: 'audio/webm; codecs="opus"',
		});
	});

	it("leaves out the audio half for a file without audio", () => {
		const source = src("a", { frameRate: 24, bitRate: 1, audioCodecs: [] });
		const configuration = decodingConfiguration(source, playable(source));
		expect(configuration?.video).toBeDefined();
		expect(configuration?.audio).toBeUndefined();
	});

	it.each([
		["an unknown frame rate", src("a", { bitRate: 1_000_000 })],
		[
			"no bit rate and no duration to average over",
			src("a", { frameRate: 24, duration_secs: null }),
		],
		[
			"no bit rate and a zero duration",
			src("a", { frameRate: 24, duration_secs: 0 }),
		],
	])("asks nothing for %s", (_, source) => {
		expect(decodingConfiguration(source, playable(source))).toBeNull();
	});

	it("asks nothing for an unplayable source", () => {
		const source = src("a", { video: "vp8", frameRate: 24, bitRate: 1 });
		expect(decodingConfiguration(source, playable(source))).toBeNull();
	});
});

describe("decodingQualities", () => {
	const ranked = (fileId: string, height = 1080, video = "h264") =>
		src(fileId, { video, height, frameRate: 24, bitRate: 5_000_000 });

	/** A browser that decodes pictures up to `maxHeight` in hardware. */
	function hardwareUpTo(maxHeight: number) {
		return vi.fn(async (c: MediaDecodingConfiguration) => {
			const hardware = (c.video?.height ?? 0) <= maxHeight;
			return {
				supported: true,
				smooth: hardware,
				powerEfficient: hardware,
				keySystemAccess: null,
			} as MediaCapabilitiesDecodingInfo;
		});
	}

	function verdictsOf(sources: MediaSource[]) {
		return chooseSource(sources, chrome.canPlay, null).verdicts;
	}

	it("resolves to nothing where the browser has no MediaCapabilities", async () => {
		const sources = [ranked("a")];
		expect(
			(await decodingQualities(sources, verdictsOf(sources), undefined)).size,
		).toBe(0);
	});

	it("records each answer, and only for playable sources it could ask about", async () => {
		const sources = [
			ranked("hw", 1080),
			ranked("sw", 2160),
			ranked("vp8", 480, "vp8"),
			src("unprobed"),
		];
		const decodingInfo = hardwareUpTo(1080);
		const qualities = await decodingQualities(sources, verdictsOf(sources), {
			decodingInfo,
		});
		expect(decodingInfo).toHaveBeenCalledTimes(2);
		expect([...qualities.keys()].sort()).toEqual(["hw", "sw"]);
		expect(qualities.get("hw")).toEqual(efficient);
		expect(qualities.get("sw")).toEqual(software);
	});

	it("counts a configuration the browser calls unsupported as neither smooth nor efficient", async () => {
		const sources = [ranked("a")];
		const capabilities: DecodingCapabilities = {
			decodingInfo: async () =>
				({
					supported: false,
					smooth: true,
					powerEfficient: true,
					keySystemAccess: null,
				}) as MediaCapabilitiesDecodingInfo,
		};
		const qualities = await decodingQualities(
			sources,
			verdictsOf(sources),
			capabilities,
		);
		expect(qualities.get("a")).toEqual(software);
	});

	it("leaves a source whose query fails unranked, without failing the rest", async () => {
		const sources = [ranked("bad", 2160), ranked("good", 1080)];
		const answer = hardwareUpTo(2160);
		const capabilities: DecodingCapabilities = {
			decodingInfo: async (c) => {
				if (c.video?.height === 2160) {
					throw new TypeError("unparseable content type");
				}
				return answer(c);
			},
		};
		const qualities = await decodingQualities(
			sources,
			verdictsOf(sources),
			capabilities,
		);
		expect([...qualities.keys()]).toEqual(["good"]);
	});
});

describe("softwareDecodeDetail", () => {
	it("names the video codec, as the core's Software detail does", () => {
		expect(softwareDecodeDetail("hevc")).toBe(
			"HEVC decodes in software here and may stutter",
		);
	});
});

// The core's own `select_downgrade` cases (`capability/select.rs`), over a
// browser that decodes H.264 and HEVC but not AV1, on a 1080p screen.
describe("selectDowngrade", () => {
	const phone = browser(["video/mp4"], ["avc1", "hvc1", "mp4a"]).canPlay;
	const uhd = src("uhd", {
		video: "hevc",
		height: 2160,
		bitRate: 60_000_000,
		size_bytes: 40_000_000_000,
	});
	const hd = src("hd", { bitRate: 8_000_000, size_bytes: 4_000_000_000 });
	const sd = src("sd", {
		height: 480,
		bitRate: 1_500_000,
		size_bytes: 700_000_000,
	});
	const hdAv1 = src("hd-av1", {
		video: "av1",
		bitRate: 3_000_000,
		size_bytes: 1_500_000_000,
	});

	function downgrade(
		sources: MediaSource[],
		from: string,
		{
			canPlay = phone,
			qualities = new Map<string, DecodingQuality>(),
			screen = 1080,
		} = {},
	) {
		return (
			selectDowngrade(sources, from, canPlay, qualities, screen)?.file_id ??
			null
		);
	}

	it("steps to the best lighter source, not the lightest", () => {
		expect(downgrade([uhd, hd, sd], "uhd")).toBe("hd");
	});

	it("finds the source a later part belongs to", () => {
		const part = (file_id: string) => ({
			file_id,
			part_number: null,
			size_bytes: 1,
			duration_secs: 3600,
			subtitle_tracks: [],
			stream_url: "",
			download_url: "",
		});
		const split = { ...uhd, parts: [part("uhd"), part("uhd-cd2")] };
		expect(downgrade([split, hd], "uhd-cd2")).toBe("hd");
	});

	it("steps down again from the source it stepped to", () => {
		expect(downgrade([uhd, hd, sd], "hd")).toBe("sd");
	});

	it("has nowhere to go from the lightest source", () => {
		expect(downgrade([uhd, hd, sd], "sd")).toBeNull();
	});

	it("never falls back to a source this browser cannot decode", () => {
		expect(downgrade([hd, hdAv1], "hd")).toBeNull();
		expect(downgrade([hd, hdAv1, sd], "hd")).toBe("sd");
	});

	it("compares bit rate where both declare one", () => {
		const long = src("extended", {
			height: 720,
			bitRate: 2_000_000,
			size_bytes: 9_000_000_000,
		});
		expect(downgrade([hd, long], "hd")).toBe("extended");
	});

	it("compares size where a bit rate is missing", () => {
		const unprobed = src("unprobed", {
			height: 720,
			size_bytes: 1_000_000_000,
		});
		expect(downgrade([hd, unprobed], "hd")).toBe("unprobed");
	});

	it("does not call an equally heavy source a downgrade", () => {
		const twin = src("twin", {
			height: 720,
			bitRate: 8_000_000,
			size_bytes: 1_000_000_000,
		});
		expect(downgrade([hd, twin], "hd")).toBeNull();
		const unprobedTwin = src("unprobed", { size_bytes: 4_000_000_000 });
		expect(downgrade([hd, unprobedTwin], "hd")).toBeNull();
	});

	it("has no answer for a file that is not among the sources", () => {
		expect(downgrade([uhd, hd], "elsewhere")).toBeNull();
	});

	it("prefers a lighter source that decodes efficiently", () => {
		const small = src("hd-small", {
			bitRate: 2_000_000,
			size_bytes: 1_000_000_000,
		});
		expect(
			downgrade([uhd, hdAv1, small], "uhd", {
				canPlay: () => true,
				qualities: new Map([
					["hd-av1", { smooth: true, powerEfficient: false }],
					["hd-small", { smooth: true, powerEfficient: true }],
				]),
			}),
		).toBe("hd-small");
	});

	it("takes the best that fits the screen, else the smallest above it", () => {
		expect(downgrade([uhd, hd, sd], "uhd", { screen: 720 })).toBe("sd");
		expect(downgrade([uhd, hd, sd], "uhd", { screen: 240 })).toBe("sd");
	});

	it("says which picture it switched to, where that is known", () => {
		expect(downgradeMessage(sd)).toBe(
			"Switched to 480p because playback kept stalling",
		);
		expect(downgradeMessage(src("audio", { video: null }))).toBe(
			"Switched to a smaller version because playback kept stalling",
		);
	});
});

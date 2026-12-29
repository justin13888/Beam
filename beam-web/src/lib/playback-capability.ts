/**
 * Which of a title's sources this browser can play, and why not the others.
 *
 * The browser counterpart of `beam-client-core::capability` (`playability()`
 * and `select_source()` in `select.rs`): every source is judged, the first
 * playable one in the server's order is chosen, and every unplayable one keeps
 * its reason so the picker can say why it is there and greyed out rather than
 * hiding it. Under direct play an unplayable file is a permanent property of
 * that file, which the viewer -- or the operator who could index a compatible
 * version -- may need to act on (`docs/architecture/components.md`).
 *
 * The browser is asked, not assumed: `HTMLMediaElement.canPlayType` and
 * `MediaSource.isTypeSupported` judge the container and codecs together, and
 * this module only translates a source's probed container and FFmpeg codec
 * names into the MIME types those two take. Where the browser also has
 * `MediaCapabilities.decodingInfo`, its smooth and power-efficient answers
 * rank the playable sources the way the core's hardware-before-software pool
 * does (`decodingQualities`), without rejecting any.
 */
import type { components } from "@/api.gen";
import { requiredBps } from "@/lib/linkSpeed";
import { DECODED_AUDIO } from "@/lib/matroska/playback";
import { resolutionLabel } from "@/lib/resolution";

type MediaSource = components["schemas"]["MediaSource"];
type AudioTrack = components["schemas"]["AudioTrack"];

/** Whether the browser can play a MIME type, `codecs` parameter included. */
export interface MediaTypeSupport {
	(type: string): boolean;
	/** The same of what a page feeds it through Media Source Extensions, which
	 * is how a Matroska file it cannot open reaches it (`lib/matroska/`, ADR-0025).
	 * Absent where the browser lacks a part that needs. */
	repackaged?: (type: string) => boolean;
}

/**
 * The browser's own answer. `canPlayType` is the authority for a `<video
 * src>` direct play; its "maybe" is taken as a yes, since a codec-qualified
 * type the browser cannot decode answers "". `MediaSource.isTypeSupported` is
 * asked as well, because some browsers hedge on `canPlayType` for types their
 * media pipeline does decode.
 */
export function browserTypeSupport(
	video: Pick<HTMLMediaElement, "canPlayType"> = document.createElement(
		"video",
	),
	mse:
		| { isTypeSupported(type: string): boolean }
		| undefined = globalThis.MediaSource,
): MediaTypeSupport {
	const support: MediaTypeSupport = (type) =>
		video.canPlayType(type) !== "" || (mse?.isTypeSupported(type) ?? false);
	if (mse && "WebAssembly" in globalThis && "Worker" in globalThis) {
		support.repackaged = (type) => mse.isTypeSupported(type);
	}
	return support;
}

/** Why a source cannot be played here, mirroring the core's `RejectionReason`
 * where the two overlap. */
export type RejectionReason =
	| "disc_structure"
	| "transport_stream"
	| "container_unsupported"
	| "no_video_stream"
	| "video_codec_unsupported"
	| "audio_codec_unsupported";

export type SourceVerdict =
	| {
			playable: true;
			/** The container's MIME type, without codecs, as the browser accepted it. */
			mimeType: string;
			/** The RFC 6381 string the browser accepted for the first video track. */
			videoCodec: string;
			/** The audio track the browser plays (the first it decodes, or else the
			 * first decoded for it) and its RFC 6381 string; null for a file with no
			 * audio. */
			audio: { track: AudioTrack; codec: string } | null;
			/** The browser cannot open the file itself, and gets it repackaged as
			 * the MP4 `mimeType` names. */
			isRepackaged?: true;
	  }
	| { playable: false; reason: RejectionReason; detail: string };

/** RFC 6381 codec strings for FFmpeg's video codec names. A representative
 * profile and level is enough: the browser is being asked whether it has a
 * decoder for the codec at all, which is what the core asks too. The HDR
 * variant is the 10-bit profile an HDR stream needs. */
const VIDEO_CODECS: Record<string, { sdr: string; hdr: string }> = {
	h264: { sdr: "avc1.640033", hdr: "avc1.6E0033" },
	hevc: { sdr: "hvc1.1.6.L153.B0", hdr: "hvc1.2.4.L153.B0" },
	av1: { sdr: "av01.0.13M.08", hdr: "av01.0.13M.10" },
	vp9: { sdr: "vp09.00.51.08", hdr: "vp09.02.51.10" },
	vp8: { sdr: "vp8", hdr: "vp8" },
	mpeg4: { sdr: "mp4v.20.9", hdr: "mp4v.20.9" },
	theora: { sdr: "theora", hdr: "theora" },
};

/** RFC 6381 codec strings for FFmpeg's audio codec names. */
const AUDIO_CODECS: Record<string, string> = {
	aac: "mp4a.40.2",
	mp3: "mp4a.6B",
	opus: "opus",
	vorbis: "vorbis",
	flac: "flac",
	ac3: "ac-3",
	eac3: "ec-3",
	dts: "dtsc",
	truehd: "mlpa",
	alac: "alac",
};

/** The codecs a WebM file may carry. Matroska is WebM's superset and FFmpeg
 * names one demuxer for both (`matroska,webm`), so a Matroska file holding
 * only these is asked about as the WebM it is in every way a browser sees. */
const WEBM_VIDEO = new Set(["vp8", "vp9", "av1"]);
const WEBM_AUDIO = new Set(["opus", "vorbis"]);

export type ContainerKind =
	"transport_stream" | "mp4" | "matroska" | "ogg" | "avi" | "mpeg_ps";

type Container = { kind: ContainerKind } | { kind: "unknown"; label: string };

/**
 * The container a source's file is in. `container_format` is FFmpeg's demuxer
 * name list (`mov,mp4,m4a,3gp,3g2,mj2`, `matroska,webm`, `mpegts`); the
 * `mime_type` is consulted only when that is absent.
 */
export function containerOf(source: MediaSource): Container {
	const raw =
		source.container_format ?? source.mime_type?.replace(/^video\//, "") ?? "";
	const names = raw.toLowerCase().split(/[,\s]+/);
	const has = (...candidates: string[]) =>
		candidates.some((c) => names.includes(c));
	if (has("mpegts", "mp2t", "m2ts", "ts")) return { kind: "transport_stream" };
	if (has("mp4", "mov", "quicktime", "m4v")) return { kind: "mp4" };
	if (has("matroska", "webm", "x-matroska")) return { kind: "matroska" };
	if (has("ogg")) return { kind: "ogg" };
	if (has("avi", "x-msvideo")) return { kind: "avi" };
	if (has("mpeg")) return { kind: "mpeg_ps" };
	return { kind: "unknown", label: names[0] || "unknown" };
}

/** What Matroska can hold that `beam-demux` puts into MP4. A browser may
 * decode others, VP8 and Vorbis among them, but not out of MP4. */
const REPACKAGED_VIDEO = new Set(["h264", "hevc", "av1", "vp9"]);
const REPACKAGED_AUDIO = new Set(["aac", "mp3", "opus", "flac", "ac3", "eac3"]);

/** What `beam-web` decodes itself where the browser does not (ADR-0027, which
 * also says why TrueHD and E-AC-3 are not here). */
const DECODED_AUDIO_CODECS = new Set(["ac3", "dts"]);

const CONTAINER_LABEL = {
	mp4: "MP4",
	matroska: "MKV",
	ogg: "Ogg",
	avi: "AVI",
	mpeg_ps: "MPEG program stream",
} as const;

/** The MIME type to ask about a container holding these codecs. */
function containerMime(
	kind: keyof typeof CONTAINER_LABEL,
	video: string,
	audio: string | null,
): string {
	switch (kind) {
		case "mp4":
			return "video/mp4";
		case "matroska":
			return WEBM_VIDEO.has(video) && (audio === null || WEBM_AUDIO.has(audio))
				? "video/webm"
				: "video/x-matroska";
		case "ogg":
			return "video/ogg";
		case "avi":
			return "video/x-msvideo";
		case "mpeg_ps":
			return "video/mpeg";
	}
}

function withCodecs(mime: string, codecs: string[]): string {
	return `${mime}; codecs="${codecs.join(", ")}"`;
}

/** FFmpeg's names normalised onto the keys of the tables above. */
function normaliseVideo(codec: string): string {
	const name = codec.trim().toLowerCase();
	if (name === "h265") return "hevc";
	if (name === "libdav1d" || name === "libaom-av1") return "av1";
	return name;
}

function normaliseAudio(codec: string): string {
	const name = codec.trim().toLowerCase();
	if (name === "mp3float" || name === "mp3") return "mp3";
	return name;
}

/**
 * Judge one source against this browser: as the file is, and, where the
 * browser cannot open a Matroska file, repackaged. A file it plays itself
 * stays with it, which needs nothing downloaded and nothing copied.
 */
export function judgeSource(
	source: MediaSource,
	canPlay: MediaTypeSupport,
): SourceVerdict {
	const asStored = judgeFile(source, canPlay);
	if (asStored.playable || !canPlay.repackaged || source.disc_structure) {
		return asStored;
	}
	if (containerOf(source).kind !== "matroska") return asStored;
	return judgeRepackaged(source, canPlay.repackaged) ?? asStored;
}

/** The verdict on a Matroska file repackaged as MP4, or null for one without
 * video, which is refused as it stands. */
function judgeRepackaged(
	source: MediaSource,
	canPlay: (type: string) => boolean,
): SourceVerdict | null {
	const video = source.video_tracks[0];
	if (!video) return null;
	const name = normaliseVideo(video.codec);
	const videoCodec = videoCodecString(video);
	if (
		!videoCodec ||
		!REPACKAGED_VIDEO.has(name) ||
		!canPlay(withCodecs("video/mp4", [videoCodec]))
	) {
		return videoUnsupported(video.codec);
	}
	const playable = (
		audio: Extract<SourceVerdict, { playable: true }>["audio"],
	): SourceVerdict => ({
		playable: true,
		mimeType: "video/mp4",
		videoCodec,
		audio,
		isRepackaged: true,
	});
	if (source.audio_tracks.length === 0) return playable(null);
	const by = (decoder: AudioDecoding) =>
		source.audio_tracks.find((t) => repackagedAudio(t, canPlay) === decoder);
	const native = by("browser");
	if (native) {
		const codec = AUDIO_CODECS[normaliseAudio(native.codec)];
		return playable({ track: native, codec });
	}
	const decoded = by("page");
	return decoded
		? playable({ track: decoded, codec: AUDIO_CODECS.flac })
		: audioUnsupported(source.audio_tracks);
}

/** Who decodes an audio track. */
type AudioDecoding = "browser" | "page";

/** Who decodes an audio track of a Matroska file repackaged as MP4, or null
 * where nobody can. */
function repackagedAudio(
	track: AudioTrack,
	canPlay: (type: string) => boolean,
): AudioDecoding | null {
	const name = normaliseAudio(track.codec);
	if (
		REPACKAGED_AUDIO.has(name) &&
		canPlay(withCodecs("audio/mp4", [AUDIO_CODECS[name]]))
	) {
		return "browser";
	}
	return DECODED_AUDIO_CODECS.has(name) && canPlay(DECODED_AUDIO)
		? "page"
		: null;
}

/** An audio track the viewer can or cannot choose. */
export interface AudioChoice {
	track: AudioTrack;
	/** Why it cannot be played, for one that cannot. */
	problem: string | null;
	/** The page decodes it, because the browser cannot: more work for the
	 * processor, and more from the battery. */
	isDecodedHere: boolean;
}

/** Every audio track of a repackaged source, in the server's order. `refused`
 * holds why the demuxer cannot read the ones it cannot, by that order. */
export function audioChoices(
	source: MediaSource,
	canPlay: MediaTypeSupport,
	refused: ReadonlyMap<number, string>,
): AudioChoice[] {
	return source.audio_tracks.map((track, index) => {
		const decoding =
			canPlay.repackaged && repackagedAudio(track, canPlay.repackaged);
		return {
			track,
			problem: decoding
				? (refused.get(index) ?? null)
				: `this browser cannot decode ${track.codec.toUpperCase()}`,
			isDecodedHere: decoding === "page",
		};
	});
}

/** What the viewer picked in the audio menu, to be found again in the next
 * episode or version. */
export type AudioPick = Pick<AudioTrack, "index" | "language" | "title">;

/**
 * Which of `choices` to play: the viewer's pick, else the one the server named
 * for them, else one in that one's language, else the first that plays.
 *
 * But for the viewer's own pick, a track the browser decodes comes before one
 * the page has to, in the same language and never a commentary for the film's
 * own sound.
 */
export function startAudio(
	choices: readonly AudioChoice[],
	serverIndex: number | null | undefined,
	pick: AudioPick | null,
): number | null {
	const named = choices[serverIndex ?? -1]?.track;
	const wanted: ((track: AudioTrack, index: number) => boolean)[] = [
		(track) => isNamedAs(track, pick) && track.index === pick?.index,
		(track) => isNamedAs(track, pick),
		(track) => !!pick?.language && track.language === pick.language,
	];
	const likeNamed: typeof wanted = [
		(_, index) => index === serverIndex,
		(track) => !!named?.language && track.language === named.language,
	];
	const find = (
		isWanted: (typeof wanted)[number],
		isAllowed: (choice: AudioChoice) => boolean = () => true,
	) => {
		const found = choices.findIndex(
			(choice, index) =>
				choice.problem === null &&
				isAllowed(choice) &&
				isWanted(choice.track, index),
		);
		return found === -1 ? null : found;
	};
	const isNative = ({ track, isDecodedHere }: AudioChoice) =>
		!isDecodedHere && (track === named || !isCommentary(track));
	for (const isWanted of wanted) {
		const found = find(isWanted);
		if (found !== null) return found;
	}
	for (const isWanted of likeNamed) {
		const found = find(isWanted, isNative);
		if (found !== null) return found;
	}
	for (const isWanted of likeNamed) {
		const found = find(isWanted);
		if (found !== null) return found;
	}
	return find(() => true, isNative) ?? find(() => true);
}

/** Whether a track says it is people talking over the film. */
function isCommentary(track: AudioTrack): boolean {
	return /comment/i.test(track.title ?? "");
}

function isNamedAs(track: AudioTrack, pick: AudioPick | null): boolean {
	return (
		pick !== null &&
		track.language === pick.language &&
		track.title === pick.title
	);
}

function videoCodecString(
	video: MediaSource["video_tracks"][number],
): string | undefined {
	const strings = VIDEO_CODECS[normaliseVideo(video.codec)];
	return video.hdr_format ? strings?.hdr : strings?.sdr;
}

function videoUnsupported(codec: string): SourceVerdict {
	return {
		playable: false,
		reason: "video_codec_unsupported",
		detail: `This browser cannot decode ${codec.toUpperCase()} video`,
	};
}

function audioUnsupported(tracks: readonly AudioTrack[]): SourceVerdict {
	const names = tracks.map((track) => track.codec.toUpperCase());
	return {
		playable: false,
		reason: "audio_codec_unsupported",
		detail: `This browser cannot decode this file's audio (${[...new Set(names)].join(", ")})`,
	};
}

/** Judge a file opened by the browser itself, in the core's order: container,
 * then video, then audio. */
function judgeFile(
	source: MediaSource,
	canPlay: MediaTypeSupport,
): SourceVerdict {
	if (source.disc_structure) {
		const disc =
			source.disc_structure === "dvd"
				? "a DVD folder rip, whose VOB files"
				: "a Blu-ray folder rip, whose M2TS files";
		return {
			playable: false,
			reason: "disc_structure",
			detail: `This is ${disc} browsers cannot open`,
		};
	}

	const container = containerOf(source);
	if (container.kind === "transport_stream") {
		return {
			playable: false,
			reason: "transport_stream",
			detail: "Browsers cannot open MPEG transport streams (TS, M2TS)",
		};
	}
	if (container.kind === "unknown") {
		return {
			playable: false,
			reason: "container_unsupported",
			detail: `This browser cannot open ${container.label.toUpperCase()} files`,
		};
	}
	const containerUnsupported: SourceVerdict = {
		playable: false,
		reason: "container_unsupported",
		detail: `This browser cannot open ${CONTAINER_LABEL[container.kind]} files`,
	};

	const video = source.video_tracks[0];
	if (!video) {
		return {
			playable: false,
			reason: "no_video_stream",
			detail: "This file has no video stream",
		};
	}
	const videoName = normaliseVideo(video.codec);
	const videoCodec = videoCodecString(video);
	if (!videoCodec) return videoUnsupported(video.codec);

	const videoMime = containerMime(container.kind, videoName, null);
	if (!canPlay(videoMime)) return containerUnsupported;
	if (!canPlay(withCodecs(videoMime, [videoCodec]))) {
		return videoUnsupported(video.codec);
	}

	if (source.audio_tracks.length === 0) {
		return { playable: true, mimeType: videoMime, videoCodec, audio: null };
	}

	// Playable when any one audio track is: a browser plays the first track it
	// can decode, as the core's `playability()` accepts any decodable track.
	let containerRefused = false;
	for (const track of source.audio_tracks) {
		const audioName = normaliseAudio(track.codec);
		const audioCodec = AUDIO_CODECS[audioName];
		if (!audioCodec) continue;
		const mime = containerMime(container.kind, videoName, audioName);
		if (canPlay(withCodecs(mime, [videoCodec, audioCodec]))) {
			return {
				playable: true,
				mimeType: mime,
				videoCodec,
				audio: { track, codec: audioCodec },
			};
		}
		// The track would move the file out of the container the browser
		// accepted (WebM to Matroska), and the browser does not open that one.
		if (mime !== videoMime && !canPlay(mime)) containerRefused = true;
	}
	if (containerRefused) return containerUnsupported;
	return audioUnsupported(source.audio_tracks);
}

/**
 * How well this browser decodes a source it can play, from
 * `MediaCapabilities.decodingInfo`: the browser's nearest analogue to the
 * core's `Playability::Hardware` / `Playability::Software` split. A source
 * that is both smooth and power-efficient is decoded the way the core calls
 * hardware; anything less is the software case. These flags rank sources and
 * never reject one: `canPlayType` already said the file plays.
 */
export interface DecodingQuality {
	smooth: boolean;
	powerEfficient: boolean;
}

/** Whether a quality is the hardware-like case the choice prefers. */
export function decodesEfficiently(quality: DecodingQuality): boolean {
	return quality.smooth && quality.powerEfficient;
}

/** The notice for a pick that decodes in software here, worded as the core's
 * `Playability::Software` detail is. `videoCodec` is the codec of the video
 * track the decoding query asked about: a quality exists only for a source
 * with one, so the caller always has it. */
export function softwareDecodeDetail(videoCodec: string): string {
	return `${videoCodec.toUpperCase()} decodes in software here and may stutter`;
}

/** The part of `navigator.mediaCapabilities` this module asks. */
export type DecodingCapabilities = Pick<MediaCapabilities, "decodingInfo">;

/**
 * The `decodingInfo` query for a source `judgeSource` found playable, or null
 * where the probe lacks what the query requires. A `file` video
 * configuration requires a bit rate and a frame rate; the bit rate falls back
 * to the file's average (size over duration), but an unknown frame rate is
 * not guessed, because the answer depends on it -- such a source is left
 * unranked rather than ranked on an invented number.
 */
export function decodingConfiguration(
	source: MediaSource,
	verdict: SourceVerdict,
): MediaDecodingConfiguration | null {
	if (!verdict.playable) return null;
	const video = source.video_tracks[0];
	if (!video?.frame_rate) return null;
	const averageBitRate =
		source.duration_secs && source.duration_secs > 0
			? Math.round((source.size_bytes * 8) / source.duration_secs)
			: null;
	const bitrate = video.bit_rate ?? averageBitRate;
	if (!bitrate) return null;

	const configuration: MediaDecodingConfiguration = {
		type: verdict.isRepackaged ? "media-source" : "file",
		video: {
			contentType: withCodecs(verdict.mimeType, [verdict.videoCodec]),
			width: video.width,
			height: video.height,
			bitrate,
			framerate: video.frame_rate,
		},
	};
	if (verdict.audio) {
		const { track, codec } = verdict.audio;
		configuration.audio = {
			// The audio half is asked as an audio type of the same container.
			contentType: withCodecs(verdict.mimeType.replace(/^video\//, "audio/"), [
				codec,
			]),
			...(track.channels ? { channels: String(track.channels) } : {}),
			...(track.bit_rate ? { bitrate: track.bit_rate } : {}),
			...(track.sample_rate ? { samplerate: track.sample_rate } : {}),
		};
	}
	return configuration;
}

/**
 * Ask the browser how well it decodes each playable source. Resolves to the
 * qualities it answered, by `file_id`; a source it was not asked about (not
 * playable, or no usable configuration) or whose query failed is absent, and
 * so unranked. Where `navigator.mediaCapabilities` does not exist (older
 * browsers, jsdom) it resolves to an empty map, which leaves `chooseSource`
 * choosing exactly as it does without one.
 */
export async function decodingQualities(
	sources: readonly MediaSource[],
	verdicts: ReadonlyMap<string, SourceVerdict>,
	capabilities: DecodingCapabilities | undefined = globalThis.navigator
		?.mediaCapabilities,
): Promise<Map<string, DecodingQuality>> {
	const qualities = new Map<string, DecodingQuality>();
	if (!capabilities) return qualities;
	await Promise.all(
		sources.map(async (source) => {
			const verdict = verdicts.get(source.file_id);
			if (!verdict) return;
			const configuration = decodingConfiguration(source, verdict);
			if (!configuration) return;
			try {
				const info = await capabilities.decodingInfo(configuration);
				qualities.set(source.file_id, {
					// A configuration the browser calls unsupported is neither
					// smooth nor efficient, whatever the other flags say; it still
					// plays, since `canPlayType` accepted it.
					smooth: info.supported && info.smooth,
					powerEfficient: info.supported && info.powerEfficient,
				});
			} catch {
				// A configuration the browser refuses to evaluate (a TypeError for
				// a content type it cannot parse) ranks nothing.
			}
		}),
	);
	return qualities;
}

export interface SourceChoice {
	/** The source to play, or null when none plays here. */
	chosen: MediaSource | null;
	/** Every source's verdict, by `file_id`, in the order given. */
	verdicts: Map<string, SourceVerdict>;
	/** The chosen source's decoding quality, where the browser reported one. */
	quality: DecodingQuality | null;
}

/** Whether `fileId` names this source: its first file, or any of its parts. */
export function sourceHoldsFile(source: MediaSource, fileId: string): boolean {
	return (
		source.file_id === fileId || source.parts.some((p) => p.file_id === fileId)
	);
}

/** Whether a link of this speed plays a source without waiting, or may: not
 * every need is known, nor every link. */
export function isCarried(source: MediaSource, linkBps: number | null) {
	return linkBps === null || (requiredBps(source) ?? 0) <= linkBps;
}

/**
 * Choose what to play: the requested source when it plays here, otherwise
 * the first playable one in the order given.
 *
 * The server lists a title's sources best first -- the primary (default
 * edition), then the tallest picture, the highest video bit rate, the largest
 * file -- so the first playable source is the highest-quality one this
 * browser can play, which is `QualityPolicy::Highest` and FR-704. The ranking
 * is not repeated here: the server's is the one every client shares.
 *
 * `requestedFileId` -- a viewer's pick, a deep link, an episode's file -- may
 * name any part of a source. An unplayable request falls back to the best
 * playable source rather than being attempted and failing.
 *
 * `qualities`, from `decodingQualities`, refines the fallback the way the
 * core's hardware-first pool does: the first playable source that decodes
 * smoothly and power-efficiently is preferred to the rest, so a source that
 * merely *can* play does not beat one that plays well. Where none does, or
 * the answers are absent or still pending, the first playable source is
 * chosen as before. A requested source is honoured whatever its quality.
 *
 * `linkBps` is the speed of the link, where it was measured and the choice is
 * still open. As in the core, only the sources it carries are chosen from, the
 * requested one included; where it carries none, the one that asks the least of
 * it wins. A source whose needs are unknown is taken to fit. The caller leaves
 * it out for a version the viewer picked.
 */
export function chooseSource(
	sources: readonly MediaSource[],
	canPlay: MediaTypeSupport,
	requestedFileId: string | null,
	qualities: ReadonlyMap<string, DecodingQuality> = new Map(),
	linkBps: number | null = null,
): SourceChoice {
	const verdicts = new Map<string, SourceVerdict>();
	for (const source of sources) {
		verdicts.set(source.file_id, judgeSource(source, canPlay));
	}
	const playable = sources.filter(
		(s) => verdicts.get(s.file_id)?.playable === true,
	);
	const carried = playable.filter((s) => isCarried(s, linkBps));
	const requested = requestedFileId
		? carried.find((s) => sourceHoldsFile(s, requestedFileId))
		: undefined;
	const isEfficient = (s: MediaSource) => {
		const quality = qualities.get(s.file_id);
		return quality !== undefined && decodesEfficiently(quality);
	};
	const efficient = playable.filter(isEfficient);
	const lightest = [...(efficient.length > 0 ? efficient : playable)].sort(
		(a, b) => (requiredBps(a) ?? 0) - (requiredBps(b) ?? 0),
	)[0];
	const chosen =
		requested ?? carried.find(isEfficient) ?? carried[0] ?? lightest ?? null;
	return {
		chosen,
		verdicts,
		quality: (chosen && qualities.get(chosen.file_id)) ?? null,
	};
}

/**
 * The source to step down to after sustained rebuffering, or null when no
 * lighter one plays here: the core's `select_downgrade`.
 *
 * The candidates are every source that demands less of the connection than
 * the one playing. They are ranked as the core's `QualityPolicy::MatchScreen`
 * ranks them: those this browser decodes efficiently before the rest, then
 * the best picture that fits the screen, else the smallest of those that do
 * not. The result is the *best* lighter source rather than the lightest, so a
 * step costs as little picture as it can.
 *
 * `currentFileId` may name any part of the source playing.
 */
export function selectDowngrade(
	sources: readonly MediaSource[],
	currentFileId: string,
	canPlay: MediaTypeSupport,
	qualities: ReadonlyMap<string, DecodingQuality>,
	screenHeight: number,
): MediaSource | null {
	const current = sources.find((s) => sourceHoldsFile(s, currentFileId));
	if (!current) return null;
	const playable = sources.filter(
		(s) => demandsLessThan(s, current) && judgeSource(s, canPlay).playable,
	);
	const efficient = playable.filter((s) => {
		const quality = qualities.get(s.file_id);
		return quality !== undefined && decodesEfficiently(quality);
	});
	const pool = [...(efficient.length > 0 ? efficient : playable)].sort(
		comparePicture,
	);
	const fitting = pool.filter(
		(s) => (s.video_tracks[0]?.height ?? 0) <= screenHeight,
	);
	return fitting.at(-1) ?? pool[0] ?? null;
}

/** Whether `candidate` needs less bandwidth than `current`: by video bit rate
 * where both declare one, by size otherwise. */
function demandsLessThan(candidate: MediaSource, current: MediaSource) {
	const candidateRate = candidate.video_tracks[0]?.bit_rate;
	const currentRate = current.video_tracks[0]?.bit_rate;
	return candidateRate != null && currentRate != null
		? candidateRate < currentRate
		: candidate.size_bytes < current.size_bytes;
}

/** Order by picture: pixels, then bit rate, then size, smallest first. */
function comparePicture(a: MediaSource, b: MediaSource): number {
	const key = (s: MediaSource) => {
		const video = s.video_tracks[0];
		return [
			(video?.width ?? 0) * (video?.height ?? 0),
			video?.bit_rate ?? 0,
			s.size_bytes,
		];
	};
	const [left, right] = [key(a), key(b)];
	for (const [i, value] of left.entries()) {
		if (value !== right[i]) return value - right[i];
	}
	return 0;
}

/** What to tell the viewer about a downgrade, worded as the native clients
 * word the core's `SelectionReason::Downgraded`. */
export function downgradeMessage(source: MediaSource): string {
	const video = source.video_tracks[0];
	const resolution = video && resolutionLabel(video.width, video.height);
	return resolution
		? `Switched to ${resolution} because playback kept stalling`
		: "Switched to a smaller version because playback kept stalling";
}

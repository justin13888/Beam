import type { components } from "@/api.gen";

type SubtitleTrack = components["schemas"]["SubtitleTrack"];

/** A subtitle track as the player's menu lists it. */
export interface PlayerTextTrack {
	/** Stable identity. */
	id: string;
	/** What the captions menu calls it. */
	label: string;
	/** Its language, where the file declared one. */
	language: string | undefined;
	/** Whether playback starts on it: the server named it for this viewer. */
	isDefault: boolean;
}

/** A subtitle file beside the media file, as the player is handed one. */
export interface SidecarTextTrack extends PlayerTextTrack {
	/** Where the player fetches it. */
	src: string;
	/** The format the player parses it as. */
	type: "vtt" | "srt" | "ssa" | "ass";
}

/** A subtitle stream inside the file, whose text arrives as the file is read
 * (`lib/matroska/`). */
export interface EmbeddedTextTrack extends PlayerTextTrack {
	/** Which of the file's own subtitle streams, counting from 0. */
	subtitleIndex: number;
}

/** The stored formats the player parses itself, by FFmpeg codec name. */
const NATIVE_FORMATS: Record<string, SidecarTextTrack["type"]> = {
	webvtt: "vtt",
	subrip: "srt",
	srt: "srt",
	ssa: "ssa",
	ass: "ass",
};

/**
 * The subtitle files beside a part the player can render, each marked default
 * when it is the one the server named for the viewer (issue #329):
 * `defaultIndex` counts every track the server lists, the file's own streams
 * included.
 *
 * A browser cannot reach a subtitle stream inside a file it opens itself, so a
 * server-named embedded track is shown only for a repackaged file
 * (`embeddedTextTracks`). A sidecar is loaded as its WebVTT conversion where the server offers one, else
 * as stored where the player parses that format, else it is left out --
 * listing a track that renders nothing would be worse than not listing it.
 */
export function sidecarTextTracks(
	tracks: SubtitleTrack[],
	defaultIndex: number | null | undefined,
	absoluteUrl: (path: string) => string,
): SidecarTextTrack[] {
	return tracks.flatMap((track, index) => {
		if (track.origin !== "sidecar" || !track.sidecar_id) return [];
		const stored = NATIVE_FORMATS[track.codec.toLowerCase()];
		const loaded = track.webvtt_url
			? { src: track.webvtt_url, type: "vtt" as const }
			: track.url && stored
				? { src: track.url, type: stored }
				: null;
		if (!loaded) return [];
		return [
			{
				id: track.sidecar_id,
				src: absoluteUrl(loaded.src),
				type: loaded.type,
				label: subtitleLabel(track),
				language: track.language ?? undefined,
				isDefault: index === defaultIndex,
			},
		];
	});
}

/** The embedded formats `beam-demux` hands over as text. */
const EMBEDDED_TEXT = new Set(["subrip", "srt", "ssa", "ass", "webvtt"]);

/**
 * The text subtitles inside a Matroska file that is repackaged for the browser.
 *
 * The file's own streams are matched by their order: the server lists them by
 * stream index, which is the order the file declares its tracks in. `refused`
 * holds the ones the demuxer found it cannot read, by that order: listed, they
 * would show nothing (`refusedSubtitles` names them instead).
 */
export function embeddedTextTracks(
	tracks: SubtitleTrack[],
	defaultIndex: number | null | undefined,
	fileId: string,
	refused: ReadonlyMap<number, string>,
): EmbeddedTextTrack[] {
	return tracks
		.map((track, index) => ({ track, isDefault: index === defaultIndex }))
		.filter(({ track }) => track.origin === "embedded")
		.map(({ track, isDefault }, subtitleIndex) => ({
			track,
			option: {
				id: `${fileId}/${subtitleIndex}`,
				label: subtitleLabel(track),
				language: track.language ?? undefined,
				isDefault,
				subtitleIndex,
			},
		}))
		.filter(({ track }) => EMBEDDED_TEXT.has(track.codec.toLowerCase()))
		.map(({ option }) => option)
		.filter(({ subtitleIndex }) => !refused.has(subtitleIndex));
}

/** The text subtitles inside a file that the demuxer cannot read, each by name
 * and with why, for the viewer to be told. */
export function refusedSubtitles(
	tracks: SubtitleTrack[],
	refused: ReadonlyMap<number, string>,
): string[] {
	return tracks
		.filter((track) => track.origin === "embedded")
		.flatMap((track, subtitleIndex) => {
			const problem = refused.get(subtitleIndex);
			// The pictures are refused too, and `imageSubtitles` names those.
			return problem !== undefined && track.is_text
				? [`${subtitleLabel(track)} (${problem})`]
				: [];
		});
}

/** What the image formats are called on the discs they come from. */
const IMAGE_FORMATS: Record<string, string> = {
	hdmv_pgs_subtitle: "PGS",
	dvd_subtitle: "VobSub",
	dvb_subtitle: "DVB",
};

/** The subtitles inside a file that are pictures, which nothing here can show:
 * each by name, for the viewer to be told. */
export function imageSubtitles(tracks: SubtitleTrack[]): string[] {
	return tracks
		.filter((track) => track.origin === "embedded" && !track.is_text)
		.map((track) => {
			const codec = track.codec.toLowerCase();
			const format = IMAGE_FORMATS[codec] ?? codec.toUpperCase();
			return `${subtitleLabel(track)} (${format})`;
		});
}

/** A track's own title, else its language's name, with forced and SDH said. */
export function subtitleLabel(track: SubtitleTrack): string {
	const name = track.title?.trim() || languageName(track.language);
	const qualifiers = [
		track.is_forced ? "Forced" : null,
		track.is_hearing_impaired ? "SDH" : null,
	].filter((q): q is string => q !== null);
	if (!name) return qualifiers.join(", ") || "Subtitles";
	return qualifiers.length > 0 ? `${name} (${qualifiers.join(", ")})` : name;
}

/** A language code as a person reads it, or the code where none is known. */
export function languageName(code: string | null | undefined): string | null {
	if (!code) return null;
	try {
		const names = new Intl.DisplayNames(undefined, { type: "language" });
		return names.of(code) ?? code;
	} catch {
		return code;
	}
}

/** The slice of `HTMLMediaElement.audioTracks` this reads and writes. */
export interface AudioTrackListLike {
	readonly length: number;
	[index: number]: { enabled: boolean };
}

/** Which audio track is playing, where the browser says. */
export function enabledAudioTrack(
	tracks: AudioTrackListLike | undefined,
): number | null {
	for (let i = 0; i < (tracks?.length ?? 0); i++) {
		if (tracks?.[i].enabled) return i;
	}
	return null;
}

/**
 * Start on the audio track the server named, where the browser exposes the
 * file's audio tracks (`HTMLMediaElement.audioTracks`, which only some
 * browsers implement). Returns whether it was applied: absent the list, or
 * with an index it does not hold, the browser keeps its own choice.
 */
export function enableAudioTrack(
	tracks: AudioTrackListLike | undefined,
	index: number | null | undefined,
): boolean {
	if (!tracks || index == null || index < 0 || index >= tracks.length) {
		return false;
	}
	for (let i = 0; i < tracks.length; i++) {
		tracks[i].enabled = i === index;
	}
	return true;
}

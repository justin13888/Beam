import type { components } from "@/api.gen";
import type { DrawnFormat } from "@/lib/matroska/drawnSubtitles";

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
	/** How it is drawn, for one that is more than text. */
	drawn: DrawnFormat | null;
}

/** The stored formats the player parses itself, by FFmpeg codec name. */
const NATIVE_FORMATS: Record<string, SidecarTextTrack["type"]> = {
	webvtt: "vtt",
	subrip: "srt",
	srt: "srt",
	ssa: "ssa",
	ass: "ass",
};

/** What the player loads for a subtitle file, or null for one it cannot
 * render. */
function sidecarFile(
	track: SubtitleTrack,
): Pick<SidecarTextTrack, "src" | "type"> | null {
	if (track.webvtt_url) return { src: track.webvtt_url, type: "vtt" };
	const stored = NATIVE_FORMATS[track.codec.toLowerCase()];
	return track.url && stored ? { src: track.url, type: stored } : null;
}

/**
 * The subtitle files beside a part the player can render, each marked default
 * when it is the one the server named for the viewer (issue #329):
 * `defaultIndex` counts every track the server lists, the file's own streams
 * included.
 *
 * The page cannot reach a subtitle stream inside a file the browser opens
 * itself, so a server-named embedded track is shown only for a repackaged file
 * (`embeddedTextTracks`). A sidecar is loaded as its WebVTT conversion where the server offers one, else
 * as stored where the player parses that format, else it is left out --
 * listing a track that renders nothing would be worse than not listing it.
 * `unofferedSubtitles` names it instead.
 */
export function sidecarTextTracks(
	tracks: SubtitleTrack[],
	defaultIndex: number | null | undefined,
	absoluteUrl: (path: string) => string,
): SidecarTextTrack[] {
	return tracks.flatMap((track, index) => {
		if (track.origin !== "sidecar" || !track.sidecar_id) return [];
		const loaded = sidecarFile(track);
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

/** The embedded formats `beam-demux` hands over, by FFmpeg codec name, each
 * with how it is drawn where it is more than text. */
const EMBEDDED: Record<string, DrawnFormat | null> = {
	subrip: null,
	srt: null,
	webvtt: null,
	ssa: "ass",
	ass: "ass",
	hdmv_pgs_subtitle: "pgs",
	dvd_subtitle: "vobsub",
};

/** How a stream inside a file is shown; undefined for one that cannot be.
 * Without a canvas to draw on, styled text is still text. */
function embeddedFormat(
	track: SubtitleTrack,
	canDraw: boolean,
): DrawnFormat | null | undefined {
	const drawn = EMBEDDED[track.codec.toLowerCase()];
	if (canDraw || !drawn) return drawn;
	return track.is_text ? null : undefined;
}

/**
 * The subtitles inside a Matroska file that is repackaged for the browser, but
 * for those `imageSubtitles` names.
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
	canDraw: boolean,
): EmbeddedTextTrack[] {
	return tracks
		.map((track, index) => ({ track, isDefault: index === defaultIndex }))
		.filter(({ track }) => track.origin === "embedded")
		.flatMap(({ track, isDefault }, subtitleIndex) => {
			const drawn = embeddedFormat(track, canDraw);
			if (drawn === undefined || refused.has(subtitleIndex)) return [];
			return [
				{
					id: `${fileId}/${subtitleIndex}`,
					label: subtitleLabel(track),
					language: track.language ?? undefined,
					isDefault,
					subtitleIndex,
					drawn,
				},
			];
		});
}

/** The subtitles inside a file that the demuxer cannot read, each by name
 * and with why, for the viewer to be told. */
export function refusedSubtitles(
	tracks: SubtitleTrack[],
	refused: ReadonlyMap<number, string>,
	canDraw: boolean,
): string[] {
	return tracks
		.filter((track) => track.origin === "embedded")
		.flatMap((track, subtitleIndex) => {
			const problem = refused.get(subtitleIndex);
			const isOffered = embeddedFormat(track, canDraw) !== undefined;
			return problem !== undefined && isOffered
				? [`${subtitleLabel(track)} (${problem})`]
				: [];
		});
}

/** What people call the formats whose FFmpeg codec name is not that already. */
const FORMAT_NAMES: Record<string, string> = {
	hdmv_pgs_subtitle: "PGS",
	dvd_subtitle: "VobSub",
	dvb_subtitle: "DVB",
	subrip: "SubRip",
	webvtt: "WebVTT",
	mov_text: "MP4 text",
};

/** A track by name and format, for one the viewer is only told of. */
function labelWithFormat(track: SubtitleTrack): string {
	const codec = track.codec.toLowerCase();
	return `${subtitleLabel(track)} (${FORMAT_NAMES[codec] ?? codec.toUpperCase()})`;
}

/** The subtitles inside a file that are pictures and cannot be shown, which all
 * are where nothing can be drawn: each by name, for the viewer to be told. */
export function imageSubtitles(
	tracks: SubtitleTrack[],
	canDraw: boolean,
): string[] {
	return tracks
		.filter((track) => track.origin === "embedded" && !track.is_text)
		.filter((track) => embeddedFormat(track, canDraw) === undefined)
		.map(labelWithFormat);
}

/** A subtitle inside the file that the browser itself put in the menu
 * (`hooks/useNativeCaptions.ts`). */
export type NativeCaption = Pick<TextTrack, "language">;

/** A language code without its region or script, in its shortest form, so that
 * the server's `eng` is a browser's `en-US`; null for one not known. */
function baseLanguage(code: string | null | undefined): string | null {
	if (!code) return null;
	try {
		const { language } = new Intl.Locale(code);
		return language === "und" ? null : language;
	} catch {
		return code;
	}
}

/**
 * The other subtitles the menu leaves out, each by name, for the viewer to be
 * told: text inside a file the browser opens itself, which the page never gets
 * to read, or in a format `beam-demux` does not hand over; and a subtitle file
 * the player cannot parse.
 *
 * Some browsers offer the text in a file they open themselves. Each one in
 * `native` stands for the first track in its language not yet accounted for:
 * the language is all the two descriptions are sure to share.
 */
export function unofferedSubtitles(
	tracks: SubtitleTrack[],
	isRepackaged: boolean,
	canDraw: boolean,
	native: readonly NativeCaption[],
): string[] {
	const unmatched = native.map(({ language }) => baseLanguage(language));
	return tracks
		.filter((track) => {
			if (track.origin === "sidecar") return sidecarFile(track) === null;
			if (!track.is_text) return false;
			if (isRepackaged) return embeddedFormat(track, canDraw) === undefined;
			const match = unmatched.indexOf(baseLanguage(track.language));
			if (match === -1) return true;
			unmatched.splice(match, 1);
			return false;
		})
		.map(labelWithFormat);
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

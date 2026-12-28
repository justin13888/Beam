/**
 * What a viewer set in the player, kept while the title page is open so a
 * move to the next part, episode or version does not undo it.
 */
import type { MediaStorage } from "@vidstack/react";
import { type MarkerKind, SKIP_MODES, type SkipModes } from "@/lib/skipMarkers";
import type { PlayerTextTrack } from "@/lib/startTracks";

/** The viewer's own choice in the captions menu. */
export type CaptionPick =
	| { kind: "off" }
	| { kind: "track"; language: string | undefined; label: string };

/**
 * The subtitles to show from the start: the viewer's pick carried over,
 * or, until they make one, the one the server named.
 *
 * A pick is carried by its label within the same language, then by language
 * alone, as each file has its own tracks. Where the new file has neither,
 * nothing is shown: the viewer has said the server's choice is not theirs.
 */
export function startCaption<T extends PlayerTextTrack>(
	tracks: readonly T[],
	pick: CaptionPick | null,
): T | null {
	if (pick === null) return tracks.find((track) => track.isDefault) ?? null;
	if (pick.kind === "off") return null;
	const sameLanguage = tracks.filter(
		(track) => track.language === pick.language,
	);
	const sameLabel = sameLanguage.find((track) => track.label === pick.label);
	return sameLabel ?? (pick.language ? (sameLanguage[0] ?? null) : null);
}

/**
 * Vidstack's `storage`, held in memory. Vidstack applies what this returns
 * each time a source becomes playable; without one it resets the speed and
 * the volume to their defaults on every source.
 *
 * Captions and position are deliberately not left to it. Vidstack remembers
 * its own default as if the viewer had picked it, and would carry the
 * server's choice for one episode over the server's choice for the next.
 * `getCaptions` answering false is what stops it from choosing at all.
 */
export class PlayerPreferences implements MediaStorage {
	captionPick: CaptionPick | null = null;
	#rate: number | null = null;
	#volume: number | null = null;
	#muted: boolean | null = null;
	#gain: number | null = null;

	async getPlaybackRate() {
		return this.#rate;
	}
	async setPlaybackRate(rate: number) {
		this.#rate = rate;
	}
	async getVolume() {
		return this.#volume;
	}
	async setVolume(volume: number) {
		this.#volume = volume;
	}
	async getMuted() {
		return this.#muted;
	}
	async setMuted(muted: boolean) {
		this.#muted = muted;
	}
	async getAudioGain() {
		return this.#gain;
	}
	async setAudioGain(gain: number | null) {
		this.#gain = gain;
	}
	async getCaptions() {
		return false;
	}
	async getLang() {
		return null;
	}
	async getTime() {
		return null;
	}
	async getVideoQuality() {
		return null;
	}
}

const AUTOPLAY_NEXT_KEY = "beam:autoplay-next";

/** Whether the next episode plays by itself: yes, until this browser's viewer
 * turns it off. */
export function readAutoplayNext(): boolean {
	try {
		return localStorage.getItem(AUTOPLAY_NEXT_KEY) !== "false";
	} catch {
		return true;
	}
}

export function writeAutoplayNext(enabled: boolean): void {
	try {
		localStorage.setItem(AUTOPLAY_NEXT_KEY, String(enabled));
	} catch {
		// Storage is disabled: the choice holds until the page reloads.
	}
}

const SKIP_MODES_KEY = "beam:skip";

/** What to do about each kind of span: a button, until this browser's viewer
 * chooses otherwise for that kind. */
export function readSkipModes(): SkipModes {
	let stored: Partial<Record<string, unknown>> = {};
	try {
		stored = Object(JSON.parse(localStorage.getItem(SKIP_MODES_KEY) ?? "{}"));
	} catch {
		// Storage is disabled, or holds something else.
	}
	const mode = (kind: MarkerKind) =>
		SKIP_MODES.find((mode) => mode === stored[kind]) ?? "button";
	return {
		recap: mode("recap"),
		intro: mode("intro"),
		credits: mode("credits"),
		preview: mode("preview"),
	};
}

export function writeSkipModes(modes: SkipModes): void {
	try {
		localStorage.setItem(SKIP_MODES_KEY, JSON.stringify(modes));
	} catch {
		// Storage is disabled: there is nowhere to keep it.
	}
}

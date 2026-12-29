/**
 * Which part of a file a viewer is offered to skip.
 *
 * The browser counterpart of `SkipMonitor` in
 * `beam-client-core/src/capability/extras.rs`, tested against its cases. Times
 * are milliseconds on the file's own timeline.
 */
import type { components } from "@/api.gen";

export type PlaybackMarker = components["schemas"]["PlaybackMarker"];
export type MarkerKind = PlaybackMarker["kind"];

/** Every kind, in the order a file usually plays them. */
export const MARKER_KINDS = [
	"recap",
	"intro",
	"credits",
	"preview",
] as const satisfies readonly MarkerKind[];

export const SKIP_MODES = ["button", "automatic", "off"] as const;
export type SkipMode = (typeof SKIP_MODES)[number];

/** What to do about each kind of span. */
export type SkipModes = Record<MarkerKind, SkipMode>;

/** A skip to offer, or to make. */
export interface SkipOffer {
	/** What is playing now, which names the button. */
	kind: MarkerKind;
	/** Where skipping lands. */
	endMs: number;
	/** Nothing worth staying for follows, so where there is a next episode it is
	 * what to offer. */
	reachesEnd: boolean;
	/** The viewer asked for this to be skipped without being asked. */
	isAutomatic: boolean;
}

/** Spans this close together are one skip. */
const TOUCHING_MS = 1_000;

/** A span ending this close to the end of the file runs to the end. */
const END_MARGIN_MS = 5_000;

interface Joined {
	mode: SkipMode;
	markers: PlaybackMarker[];
	startMs: number;
	endMs: number;
}

/** `markers` in order, without the kinds left alone, and with those that touch
 * and are treated the same joined. A kind this build cannot name is left out
 * (ADR-0021). */
function join(
	markers: readonly PlaybackMarker[],
	modes: SkipModes,
): readonly Joined[] {
	const joined: Joined[] = [];
	const wanted = markers
		.filter(({ kind }) => MARKER_KINDS.includes(kind) && modes[kind] !== "off")
		.sort((a, b) => a.start_ms - b.start_ms);
	for (const marker of wanted) {
		const mode = modes[marker.kind];
		const last = joined.at(-1);
		if (last?.mode === mode && marker.start_ms <= last.endMs + TOUCHING_MS) {
			last.endMs = Math.max(last.endMs, marker.end_ms);
			last.markers.push(marker);
		} else {
			joined.push({
				mode,
				markers: [marker],
				startMs: marker.start_ms,
				endMs: marker.end_ms,
			});
		}
	}
	return joined;
}

/** Decides which skip to offer as a file plays. */
export class SkipMonitor {
	#joined: readonly Joined[] = [];
	/** Where the span the viewer moved into starts. They chose to be there, so
	 * it is offered and not skipped for them. */
	#enteredBySeek: number | null = null;

	/** Another file is playing, or the viewer's choices changed. */
	load(markers: readonly PlaybackMarker[], modes: SkipModes): void {
		this.#joined = join(markers, modes);
		this.#enteredBySeek = null;
	}

	/** The skip to offer at `positionMs`, if any. `isSeek` says a seek or a
	 * resume landed there, rather than playback reaching it. */
	offer(
		positionMs: number,
		durationMs: number | null,
		isSeek: boolean,
	): SkipOffer | null {
		const here = this.#joined.filter(
			(span) => span.startMs <= positionMs && positionMs < span.endMs,
		);
		const span = here.find(({ mode }) => mode === "automatic") ?? here[0];
		if (!span) {
			this.#enteredBySeek = null;
			return null;
		}
		if (isSeek) this.#enteredBySeek = span.startMs;
		else if (this.#enteredBySeek !== span.startMs) this.#enteredBySeek = null;
		const started = span.markers.filter((m) => m.start_ms <= positionMs);
		return {
			kind: started[started.length - 1].kind,
			endMs: span.endMs,
			reachesEnd:
				durationMs !== null && span.endMs >= durationMs - END_MARGIN_MS,
			isAutomatic: span.mode === "automatic" && this.#enteredBySeek === null,
		};
	}
}

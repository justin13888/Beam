/**
 * Where playback of a title starts, and how a position moves between its
 * versions.
 *
 * The browser counterpart of `beam-client-core`'s `timeline.rs` (a source's
 * parts laid end to end) and `start_position_secs` in `catalog/watching.rs`
 * (the near-end rule), tested against the same cases. Positions within a part
 * are milliseconds, as the core's are, and seconds at the edges, where the
 * media element and the server's API are.
 */
import type { components } from "@/api.gen";
import { sourceHoldsFile } from "@/lib/playback-capability";

type MediaSource = components["schemas"]["MediaSource"];
type SourcePart = components["schemas"]["SourcePart"];
type UserTitleState = components["schemas"]["UserTitleState"];

/** What the timeline reads of a part. */
export type TimelinePart = Pick<SourcePart, "duration_secs">;

/** A position within one part of a source. */
export interface PartPosition {
	/** Which part, from 0. */
	index: number;
	/** How far into it, in milliseconds. */
	offsetMs: number;
}

/** The fraction of a known duration from which a resume point counts as the
 * end, so Play starts the title again rather than in its credits. The core's
 * `NEAR_END_FRACTION`, which is the server's `COMPLETED_THRESHOLD`. */
export const NEAR_END_FRACTION = 0.95;

/**
 * Where Play starts, in seconds, from where the viewer stopped: the resume
 * point, or 0 when there is none or it is at or past `NEAR_END_FRACTION` of a
 * known, positive duration.
 */
export function startPositionSecs(
	resumeSecs: number,
	durationSecs: number | null | undefined,
): number {
	if (!Number.isFinite(resumeSecs) || resumeSecs <= 0) return 0;
	const nearEnd =
		durationSecs != null &&
		durationSecs > 0 &&
		resumeSecs >= durationSecs * NEAR_END_FRACTION;
	return nearEnd ? 0 : resumeSecs;
}

function durationMs(part: TimelinePart): number | null {
	return part.duration_secs == null
		? null
		: Math.trunc(part.duration_secs * 1000);
}

/** How far into the whole source `offsetMs` into the part at `index` is. From
 * a part whose start cannot be known -- one after a part of unknown length --
 * the offset is all there is. */
export function partAbsoluteMs(
	parts: readonly TimelinePart[],
	index: number,
	offsetMs: number,
): number {
	const offset = Math.max(0, offsetMs);
	let before = 0;
	for (const part of parts.slice(0, index)) {
		const duration = durationMs(part);
		if (duration === null) return offset;
		before += duration;
	}
	return before + offset;
}

/** The part `absoluteMs` into the whole source falls in, and how far into it.
 * A moment past the end stays in the last part. */
export function partLocate(
	parts: readonly TimelinePart[],
	absoluteMs: number,
): PartPosition {
	let remaining = Math.max(0, absoluteMs);
	for (const [index, part] of parts.entries()) {
		const duration = durationMs(part);
		if (
			duration === null ||
			index === parts.length - 1 ||
			remaining < duration
		) {
			return { index, offsetMs: remaining };
		}
		remaining -= duration;
	}
	return { index: 0, offsetMs: 0 };
}

/** The files a source plays, in order. `parts` is never empty on the wire; a
 * source without them is its own single part. */
export function partsOf(source: MediaSource): SourcePart[] {
	if (source.parts.length > 0) return source.parts;
	return [
		{
			file_id: source.file_id,
			size_bytes: source.size_bytes,
			duration_secs: source.duration_secs,
			subtitle_tracks: source.subtitle_tracks,
			default_subtitle_track_index: source.default_subtitle_track_index,
			stream_url: source.stream_url,
			download_url: source.download_url,
		},
	];
}

/** The moment of `from` at `position`, in `to`: the same scene of the film,
 * however each version is split into parts. */
export function carryPosition(
	from: MediaSource,
	position: PartPosition,
	to: MediaSource,
): PartPosition {
	return partLocate(
		partsOf(to),
		partAbsoluteMs(partsOf(from), position.index, position.offsetMs),
	);
}

/** Where the file a link names falls in `chosen`: the start of that part, even
 * where `chosen` is another version. The beginning when no source holds it. */
export function linkedPoint(
	sources: readonly MediaSource[],
	chosen: MediaSource,
	fileId: string | null,
): PartPosition {
	const linked = fileId
		? sources.find((source) => sourceHoldsFile(source, fileId))
		: undefined;
	if (!linked) return { index: 0, offsetMs: 0 };
	const index = partsOf(linked).findIndex((part) => part.file_id === fileId);
	const start = { index: Math.max(0, index), offsetMs: 0 };
	return linked === chosen ? start : carryPosition(linked, start, chosen);
}

/** The part of the server's per-title state a resume point is read from. */
export type ResumeState = Pick<
	UserTitleState,
	"position_secs" | "duration_secs" | "last_file_id"
>;

/**
 * Where `chosen` resumes, from the title's stored state.
 *
 * The state names the file last played and the position within it, so a
 * position saved in another version is carried across by `carryPosition`. The
 * near-end rule judges only a file that ends the title: the end of an earlier
 * part of a multi-part movie is where the next part starts, not the end of
 * the film. Null when there is nothing to resume.
 */
export function resumePoint(
	sources: readonly MediaSource[],
	chosen: MediaSource,
	state: ResumeState | null | undefined,
): PartPosition | null {
	if (!state) return null;
	const { position_secs, duration_secs, last_file_id } = state;
	const saved = last_file_id
		? sources.find((source) => sourceHoldsFile(source, last_file_id))
		: undefined;
	const from = saved ?? chosen;
	const parts = partsOf(from);
	const index = Math.max(
		0,
		parts.findIndex((part) => part.file_id === last_file_id),
	);
	const endsTitle = index === parts.length - 1;
	const start = startPositionSecs(
		position_secs,
		endsTitle ? duration_secs : null,
	);
	if (start === 0) return null;
	const position = { index, offsetMs: start * 1000 };
	return from === chosen ? position : carryPosition(from, position, chosen);
}

/**
 * How much of a film to hold ahead of the viewer: the browser counterpart of
 * `beam-client-core/src/capability/buffering.rs`, with its figures and tested
 * against its cases. It is for what Beam feeds the browser itself; how far the
 * browser reads a file it opens is the browser's own affair.
 */

const AHEAD_MS = 60_000;
/** On a connection somebody pays for by the byte. */
const METERED_AHEAD_MS = 20_000;
const MOST_BYTES = 128 * 1024 * 1024;
const LEAST_BYTES = 16 * 1024 * 1024;

export interface BufferGoal {
	aheadMs: number;
	aheadBytes: number;
}

/** How far ahead to read a file that averages `averageBps`, in a player that
 * may use `memoryBytes`. The seconds come down with the bytes, so a player that
 * counts only one of them is held by both. */
export function bufferGoal(
	averageBps: number | null,
	memoryBytes: number,
	isMetered: boolean,
): BufferGoal {
	const aheadBytes = Math.min(
		Math.max(Math.floor(memoryBytes / 4), LEAST_BYTES),
		MOST_BYTES,
	);
	const wantedMs = isMetered ? METERED_AHEAD_MS : AHEAD_MS;
	const fitsMs = averageBps
		? Math.floor((aheadBytes * 8_000) / averageBps)
		: Number.POSITIVE_INFINITY;
	return { aheadMs: Math.min(wantedMs, fitsMs), aheadBytes };
}

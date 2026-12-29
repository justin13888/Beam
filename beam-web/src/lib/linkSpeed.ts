/**
 * How fast the link to the server is, and what that says about a version.
 *
 * The browser counterpart of `beam-client-core/src/capability/link_speed.rs`,
 * with its figures and tested against its cases. The link is measured by timing
 * random bytes the server sends for the purpose, before the first play and not
 * during it.
 */
import type { components } from "@/api.gen";
import { apiClient } from "@/lib/apiClient";

type MediaSource = components["schemas"]["MediaSource"];

/** How many bytes a measurement asks for, one request after another until one
 * has taken `ENOUGH_MS`. All of it at once would cost a slow link all of it: a
 * proxy has sent most of an answer on before the page can call it off, and the
 * film's first bytes wait behind it. */
const PROBE_STEPS = [256 * 1024, 1024 * 1024, 2560 * 1024];

/** How long an answer has to have been arriving for its speed to be the link's. */
const ENOUGH_MS = 400;

/** When a measurement stops, whatever has arrived by then. */
export const PROBE_MS = 2_500;

/** The least that has to arrive for a speed to be read from it. */
const LEAST_BYTES = 16 * 1024;

/** How long a measured speed is believed before a first play. */
export const REMEMBERED_MS = 600_000;

/** How long it is believed while films play, when nothing is measured. */
export const REMEMBERED_PLAYING_MS = 12 * 3_600_000;

/** The speed a link needs to play a version without waiting, in bits per
 * second: its average rate and a quarter more. Null where neither its length
 * nor its bit rate is known. */
export function requiredBps(source: MediaSource): number | null {
	const { size_bytes, duration_secs } = source;
	const average =
		duration_secs && duration_secs >= 1 && size_bytes > 0
			? (size_bytes * 8) / duration_secs
			: source.video_tracks[0]?.bit_rate;
	return average ? Math.floor(average * 1.25) : null;
}

/** What was timed of a probe's answer: how much had arrived, and when. */
export interface Arrival {
	atMs: number;
	bytes: number;
}

/** The speed `arrivals` show, in bits per second, read from the second half of
 * the time alone: the first is TCP finding out how fast it may go. */
export function measuredBps(arrivals: readonly Arrival[]): number | null {
	const first = arrivals[0];
	const last = arrivals.at(-1);
	if (!first || !last || last.bytes - first.bytes < LEAST_BYTES) return null;
	const half = first.atMs + (last.atMs - first.atMs) / 2;
	const from =
		arrivals.filter(({ atMs }) => atMs <= half && atMs < last.atMs).at(-1) ??
		first;
	const tookMs = Math.max(last.atMs - from.atMs, 1);
	return Math.floor(((last.bytes - from.bytes) * 8_000) / tookMs);
}

/** `navigator.connection`, which only Chromium has. */
interface NetworkInformation {
	type?: string;
	saveData?: boolean;
}

function connection(): NetworkInformation | undefined {
	return (navigator as { connection?: NetworkInformation }).connection;
}

/** Whether somebody pays for the connection by the byte, as far as the browser
 * says. Firefox and Safari say nothing, which is taken for no. */
export function isMetered(): boolean {
	const network = connection();
	return network?.saveData === true || network?.type === "cellular";
}

/** The speeds measured lately, by the kind of network. One page has one
 * server. */
export class LinkSpeeds {
	readonly #byNetwork = new Map<string, { bps: number; atMs: number }>();

	constructor(private readonly nowMs: () => number) {}

	/** The speed of `network`, if it was measured within `believedMs`. */
	find(network: string, believedMs: number): number | null {
		const found = this.#byNetwork.get(network);
		return found && this.nowMs() - found.atMs < believedMs ? found.bps : null;
	}

	remember(network: string, bps: number): void {
		this.#byNetwork.set(network, { bps, atMs: this.nowMs() });
	}

	forget(): void {
		this.#byNetwork.clear();
	}
}

const speeds = new LinkSpeeds(() => performance.now());

/** What was measured says nothing of the network the device joins next. */
export function forgetLinkSpeeds(): void {
	speeds.forget();
}
window.addEventListener("offline", forgetLinkSpeeds);

/**
 * The speed of the link to the server, in bits per second: the one remembered,
 * or else, where `mayMeasure` allows it, one measured now. Null where nothing
 * was measured or could be, which is never an error: a version can be chosen
 * without it.
 */
export async function linkSpeed(mayMeasure: boolean): Promise<number | null> {
	const network = connection()?.type ?? "";
	const remembered = speeds.find(network, REMEMBERED_MS);
	if (remembered !== null || !mayMeasure) return remembered;
	const bps = await probeLinkSpeed();
	if (bps !== null) speeds.remember(network, bps);
	return bps;
}

/** The speed to choose the next episode by: the last one measured, since
 * measuring now would take from the film playing. */
export function linkSpeedWhilePlaying(): number | null {
	return speeds.find(connection()?.type ?? "", REMEMBERED_PLAYING_MS);
}

/** The speed of the link, by link probes that grow until one can be timed. */
async function probeLinkSpeed(): Promise<number | null> {
	const signal = AbortSignal.timeout(PROBE_MS);
	let bps: number | null = null;
	for (const bytes of PROBE_STEPS) {
		const arrivals = await timeProbe(bytes, signal);
		bps = measuredBps(arrivals) ?? bps;
		const [first, last] = [arrivals[0], arrivals.at(-1)];
		if (!first || !last || signal.aborted) break;
		if (last.atMs - first.atMs >= ENOUGH_MS) break;
	}
	return bps;
}

/** When the bytes of a link probe arrived. Empty where it was refused. */
async function timeProbe(
	size: number,
	signal: AbortSignal,
): Promise<Arrival[]> {
	const arrivals: Arrival[] = [];
	try {
		const { data } = await apiClient.GET("/v1/link-probe", {
			params: { query: { bytes: size } },
			credentials: "include",
			cache: "no-store",
			parseAs: "stream",
			signal,
		});
		const reader = data?.getReader();
		let bytes = 0;
		while (reader) {
			const { done, value } = await reader.read();
			if (done) break;
			bytes += value.length;
			arrivals.push({ atMs: performance.now(), bytes });
		}
	} catch {
		// Running out of time is how a slow link is measured, and one that breaks
		// has shown its speed up to there.
	}
	return arrivals;
}

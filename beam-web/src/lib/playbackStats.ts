/**
 * What playback is doing, for a viewer who asked to see it (#745).
 *
 * All of it is read in the page and none of it is sent anywhere. A copy is
 * made to be pasted in public, so nothing here may say who is watching, what,
 * or from which server: a row holds only what is named below, never a title, a
 * file name, an id, an address, or how long the film is.
 */
import type { components } from "@/api.gen";
import type { Transfer } from "@/lib/matroska/rangeReader";
import {
	containerName,
	formatBitRate,
	joinDetails,
	neededSpeed,
} from "@/lib/mediaLabels";
import type { PlaybackFailureKind } from "@/lib/playbackFailure";
import type { StallCause } from "@/lib/playbackRecovery";
import { formatDuration } from "@/lib/utils";

type Schemas = components["schemas"];

/** The part of the media element this reads. */
export type StatsElement = Pick<
	HTMLVideoElement,
	| "currentTime"
	| "playbackRate"
	| "buffered"
	| "videoWidth"
	| "videoHeight"
	| "clientWidth"
	| "clientHeight"
> &
	Partial<Pick<HTMLVideoElement, "getVideoPlaybackQuality">>;

/** Who opens the file: the browser, Beam in the page (ADR-0025), or the
 * television it is cast to. */
export type Delivery = "browser" | "repackaged" | "cast";

const DELIVERY_NAMES: Record<Delivery, string> = {
	browser: "Original file, opened by the browser",
	repackaged: "Original streams, repackaged in this page",
	cast: "Original file, on another device",
};

export interface PlaybackStatsInput {
	delivery: Delivery;
	source: Schemas["MediaSource"];
	/** Which of the source's parts plays. The server describes the tracks of
	 * the first alone. */
	partIndex: number;
	part: Pick<Schemas["SourcePart"], "size_bytes" | "duration_secs">;
	/** Which of the source's audio tracks plays, where that is known. */
	audioIndex: number | null;
	/** Beam decodes the sound itself (ADR-0027). */
	isAudioDecodedHere: boolean;
	stalls: Stalls;
	/** The speed the link was last measured at, before playback. */
	linkBps?: number | null;
	/** From asking for the film to its playing. */
	startMs?: number | null;
	/** Failed reads tried again. */
	retries?: number;
	/** Why playback stopped, where it did. */
	stopped?: PlaybackFailureKind | null;
}

/** How often playback stopped for want of data, and for how long together. */
export interface Stalls {
	count: number;
	totalMs: number;
	/** How many waited for each thing. */
	causes: Partial<Record<StallCause, number>>;
}

const CAUSE_NAMES: Record<StallCause, string> = {
	slow_link: "slow connection",
	outage: "server unreachable",
	decoder: "slow device",
};

const STOP_NAMES: Record<PlaybackFailureKind, string> = {
	network: "server unreachable",
	session: "session ended",
	missing: "file missing",
	stopped: "stopped by an administrator",
	unsupported: "not playable here",
	server: "server errors",
	unknown: "unknown",
};

export interface StatRow {
	label: string;
	value: string;
}

/** The rows to show. One whose value nobody knows is left out. */
export function playbackStats(
	{
		delivery,
		source,
		partIndex,
		part,
		audioIndex,
		isAudioDecodedHere,
		stalls,
		linkBps,
		startMs,
		retries,
		stopped,
	}: PlaybackStatsInput,
	element: StatsElement | null,
	transfer: Transfer | null,
	pixelRatio: number,
): StatRow[] {
	const isFirstPart = partIndex === 0;
	const video = isFirstPart ? source.video_tracks[0] : undefined;
	const audio = isFirstPart ? source.audio_tracks[audioIndex ?? -1] : undefined;
	const bitRate = part.duration_secs
		? (part.size_bytes * 8) / part.duration_secs
		: null;
	// What the element says is of this device, which shows nothing of a film
	// that plays on another.
	const local = delivery === "cast" ? null : element;

	const rows: [string, string | null | undefined][] = [
		["Delivery", DELIVERY_NAMES[delivery]],
		["Container", containerName(source)],
		[
			"Video",
			video &&
				joinDetails(
					video.codec.toUpperCase(),
					`${video.width}x${video.height}`,
					!!video.frame_rate && `${round(video.frame_rate, 3)} fps`,
					video.hdr_format,
				),
		],
		[
			"Audio",
			audio &&
				joinDetails(
					audio.codec.toUpperCase(),
					audio.channel_layout ?? `${audio.channels} ch`,
					!!audio.sample_rate && `${round(audio.sample_rate / 1000, 1)} kHz`,
					isAudioDecodedHere && "decoded by Beam",
				),
		],
		["Average bit rate", bitRate ? formatBitRate(bitRate) : null],
		["Picture", local && picture(local, pixelRatio)],
		["Dropped frames", local && droppedFrames(local)],
		[
			"Buffer",
			local && `${(bufferedTo(local) - local.currentTime).toFixed(1)} s`,
		],
		["Speed needed", neededSpeed(source)?.replace(/^Needs /, "")],
		["Speed measured", linkBps ? formatBitRate(linkBps) : null],
		["Connection", transfer && formatBitRate(transfer.bitsPerSecond)],
		[
			"Stalls",
			stalls.count === 0
				? "0"
				: `${stalls.count} (${(stalls.totalMs / 1000).toFixed(1)} s): ${describeCauses(stalls)}`,
		],
		["Started in", startMs ? `${(startMs / 1000).toFixed(1)} s` : null],
		["Retries", retries ? String(retries) : null],
		["Stopped", stopped && STOP_NAMES[stopped]],
		["Speed", element && `${element.playbackRate}x`],
		["Position", element && formatDuration(element.currentTime)],
	];
	return rows.flatMap(([label, value]) => (value ? [{ label, value }] : []));
}

/** The rows as text to paste into a report. */
export function statsReport(rows: readonly StatRow[]): string {
	return ["Beam playback stats (web)"]
		.concat(rows.map(({ label, value }) => `${label}: ${value}`))
		.join("\n");
}

function describeCauses({ causes }: Stalls): string {
	const names = Object.keys(CAUSE_NAMES) as StallCause[];
	return names
		.filter((cause) => causes[cause])
		.map((cause) => `${CAUSE_NAMES[cause]} ${causes[cause]}`)
		.join(", ");
}

function round(value: number, digits: number): number {
	return Number(value.toFixed(digits));
}

/** The picture as decoded, and the device pixels it is drawn in. */
function picture(element: StatsElement, pixelRatio: number): string | null {
	const { videoWidth, videoHeight, clientWidth, clientHeight } = element;
	if (videoWidth === 0 || videoHeight === 0) return null;
	const width = Math.round(clientWidth * pixelRatio);
	const height = Math.round(clientHeight * pixelRatio);
	return `${videoWidth}x${videoHeight} in ${width}x${height}`;
}

function droppedFrames(element: StatsElement): string | null {
	const quality = element.getVideoPlaybackQuality?.();
	if (!quality) return null;
	return `${quality.droppedVideoFrames} of ${quality.totalVideoFrames}`;
}

/** Where in the film what is buffered from where playback is ends. */
export function bufferedTo({
	buffered,
	currentTime,
}: Pick<StatsElement, "buffered" | "currentTime">): number {
	for (let i = 0; i < buffered.length; i++) {
		if (buffered.start(i) <= currentTime && currentTime <= buffered.end(i)) {
			return buffered.end(i);
		}
	}
	return currentTime;
}

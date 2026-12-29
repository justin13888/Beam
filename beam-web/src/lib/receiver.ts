/**
 * Handing a film to something that is not this page: a television, or another
 * player on this computer.
 *
 * Whatever is handed over is a media grant's address (ADR-0022), which opens
 * one file for four hours and says nothing about the session. Which version a
 * television can play, and when a grant is replaced, follow
 * `beam-client-core/src/capability/receiver.rs`, tested against its cases.
 */
import type { components } from "@/api.gen";
import { env } from "@/env";
import { apiClient } from "@/lib/apiClient";
import { sourceHoldsFile } from "@/lib/playback-capability";
import { apiError } from "@/lib/problem";

type MediaSource = components["schemas"]["MediaSource"];

/** Google Cast's default media receiver, or an AirPlay receiver. */
export type Receiver = "cast" | "airplay";

/** The kind of receiver this browser's own picker offers. */
export function browserReceiver(): Receiver {
	return "WebKitPlaybackTargetAvailabilityEvent" in window ? "airplay" : "cast";
}

/** Whether every receiver of this kind plays `source`. */
function plays(receiver: Receiver, source: MediaSource): boolean {
	const video = source.video_tracks[0];
	if (!video || source.disc_structure != null) return false;
	const containers = (source.container_format ?? "")
		.split(",")
		.map((name) => name.trim());
	const isMp4 = containers.includes("mp4");
	const fits = (width: number, height: number) =>
		video.width <= width && video.height <= height;
	const audio =
		source.audio_tracks.find((track) => track.is_default) ??
		source.audio_tracks[0];
	const sounds = (...codecs: string[]) =>
		audio === undefined || codecs.includes(audio.codec);
	if (receiver === "airplay") {
		return (
			(isMp4 || containers.includes("mov")) &&
			["h264", "hevc"].includes(video.codec) &&
			sounds("aac", "mp3", "ac3", "eac3", "alac") &&
			fits(3840, 2160)
		);
	}
	// FFmpeg names Matroska and WebM alike, and only WebM is played: the one
	// that holds these codecs is as good as one.
	const isPlayed =
		(isMp4 && video.codec === "h264" && sounds("aac", "mp3")) ||
		(containers.includes("webm") &&
			video.codec === "vp8" &&
			sounds("opus", "vorbis"));
	return isPlayed && video.hdr_format == null && fits(1920, 1080);
}

/** The version to hand `receiver`: the one playing where it can play that,
 * else the first of `sources` it can. Null where it can play none. */
export function receiverSource(
	sources: readonly MediaSource[],
	currentFileId: string | null,
	receiver: Receiver,
): MediaSource | null {
	const playable = sources.filter((source) => plays(receiver, source));
	const current = playable.find(
		(source) =>
			currentFileId !== null && sourceHoldsFile(source, currentFileId),
	);
	return current ?? playable[0] ?? null;
}

/** How long before a grant expires it is replaced. */
const RENEWAL_LEAD_MS = 600_000;
/** The longest one is kept, whatever this computer's clock makes of it. */
const LONGEST_KEPT_MS = 12_600_000;
/** The shortest, so a clock far ahead does not ask without end. */
const SHORTEST_KEPT_MS = 300_000;

/** How long from now to replace a grant, so that what plays on it never
 * stops. */
export function grantRenewalDelayMs(expiresAtMs: number, nowMs: number) {
	return Math.min(
		LONGEST_KEPT_MS,
		Math.max(SHORTEST_KEPT_MS, expiresAtMs - nowMs - RENEWAL_LEAD_MS),
	);
}

/** An address that opens one file without the session. */
export interface MediaGrant {
	fileId: string;
	url: string;
	expiresAtMs: number;
}

export async function requestGrant(fileId: string): Promise<MediaGrant> {
	const { data, error } = await apiClient.POST("/v1/files/{file_id}/grant", {
		params: { path: { file_id: fileId } },
		credentials: "include",
	});
	if (error) throw apiError(error, "The server gave no link to this file");
	return {
		fileId,
		// A receiver has no page for an address to be relative to.
		url: new URL(data.stream_url, env.C_STREAM_SERVER_URL).href,
		expiresAtMs: Date.parse(data.expires_at),
	};
}

/** A playlist of `entries`, which most players open. */
export function playlist(
	entries: readonly { url: string; title: string; durationSecs: number }[],
): string {
	const lines = entries.flatMap(({ url, title, durationSecs }) => [
		`#EXTINF:${Math.round(durationSecs)},${title.replace(/[\r\n]+/g, " ")}`,
		url,
	]);
	return `${["#EXTM3U", ...lines].join("\n")}\n`;
}

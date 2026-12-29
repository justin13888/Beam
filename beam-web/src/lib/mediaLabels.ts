/**
 * Titles, episodes and files in the words every client uses for them: the
 * browser counterpart of `beam-client-core`'s `resolution.rs` and the Android
 * client's `Format`.
 */
import type { components } from "@/api.gen";
import { requiredBps } from "@/lib/linkSpeed";
import { type ContainerKind, containerOf } from "@/lib/playback-capability";
import { resolutionLabel } from "@/lib/resolution";

type Schemas = components["schemas"];
type MediaSource = Schemas["MediaSource"];

/** The parts that are known, separated by a middle dot. */
export function joinDetails(
	...parts: (string | null | undefined | false)[]
): string {
	return parts.filter(Boolean).join(" · ");
}

/** The title to show, preferring the viewer's own language, as the core does. */
export function displayTitle(title: Schemas["Title"]): string {
	return title.localized ?? title.original;
}

/** A show's art, else that of the first season to have any: a show's first
 * season can be specials, which often have none. */
export function posterPath(media: Schemas["MediaMetadata"]): string | null {
	if (media.poster_url || media.media_type === "movie") {
		return media.poster_url ?? null;
	}
	return media.seasons.find((s) => s.poster_url)?.poster_url ?? null;
}

/** `1h 45m`, or `45m` under an hour. Null for an unknown running time. */
export function formatRuntime(
	minutes: number | null | undefined,
): string | null {
	const total = Math.round(minutes ?? 0);
	if (total <= 0) return null;
	const hours = Math.floor(total / 60);
	const rest = total % 60;
	return [hours > 0 && `${hours}h`, rest > 0 && `${rest}m`]
		.filter(Boolean)
		.join(" ");
}

/** What is left of a title part-way through. Null when its length is unknown. */
export function formatRemaining(
	positionSecs: number,
	durationSecs: number | null | undefined,
): string | null {
	if (durationSecs == null) return null;
	const left = formatRuntime((durationSecs - positionSecs) / 60);
	return left ? `${left} left` : "Nearly finished";
}

/** `S2 E4`, or as much of it as is known. */
export function episodeCode(
	season: number | null | undefined,
	episode: number | null | undefined,
): string | null {
	const code = [
		season != null && `S${season}`,
		episode != null && `E${episode}`,
	]
		.filter(Boolean)
		.join(" ");
	return code || null;
}

export function countOf(count: number, noun: string): string {
	return `${count} ${noun}${count === 1 ? "" : "s"}`;
}

/** `4.2 GB`: decimal units, which is what a file's size is quoted in
 * wherever a viewer will compare it. */
export function formatFileSize(bytes: number): string {
	const units = ["B", "kB", "MB", "GB", "TB"];
	let scaled = bytes;
	let unit = 0;
	while (scaled >= 1000 && unit < units.length - 1) {
		scaled /= 1000;
		unit += 1;
	}
	return `${unit === 0 ? scaled : scaled.toFixed(1)} ${units[unit]}`;
}

/** `24.0 Mbps`. */
export function formatBitRate(bitsPerSecond: number): string {
	return `${(bitsPerSecond / 1_000_000).toFixed(1)} Mbps`;
}

/** `Needs 10.0 Mbps`: the connection a version plays over without waiting. */
export function neededSpeed(source: MediaSource): string | null {
	const needed = requiredBps(source);
	return needed ? `Needs ${formatBitRate(needed)}` : null;
}

const CONTAINER_NAMES: Record<ContainerKind, string> = {
	mp4: "MP4",
	matroska: "MKV",
	transport_stream: "TS",
	mpeg_ps: "MPEG",
	ogg: "OGG",
	avi: "AVI",
};

export function containerName(source: MediaSource): string | null {
	const container = containerOf(source);
	if (container.kind !== "unknown") return CONTAINER_NAMES[container.kind];
	return container.label === "unknown" ? null : container.label.toUpperCase();
}

/** A version of a title in a few words: `Director's Cut · 1080p · HEVC`. */
export function sourceLabel(source: MediaSource): string {
	const video = source.video_tracks[0];
	return (
		joinDetails(
			source.edition,
			video && resolutionLabel(video.width, video.height),
			video?.codec.toUpperCase(),
		) || "Original"
	);
}

/** A version with all that tells it from another of the same resolution:
 * `1080p · HEVC · HDR10 · 24.0 Mbps · MKV · 18.0 GB`. */
export function sourceDetails(source: MediaSource): string {
	const video = source.video_tracks[0];
	return joinDetails(
		sourceLabel(source),
		video?.hdr_format,
		!!video?.bit_rate && formatBitRate(video.bit_rate),
		containerName(source),
		formatFileSize(source.size_bytes),
	);
}

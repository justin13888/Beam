import "@vidstack/react/player/styles/default/theme.css";
import "@vidstack/react/player/styles/default/layouts/video.css";

import {
	isVideoProvider,
	MediaPlayer,
	type MediaPlayerInstance,
	MediaProvider,
	type PlayerSrc,
	Poster,
	Track,
	VIDEO_TYPES,
} from "@vidstack/react";
import {
	DefaultVideoLayout,
	defaultLayoutIcons,
} from "@vidstack/react/player/layouts/default";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { MEDIA_ERR_SRC_NOT_SUPPORTED } from "@/lib/playbackFailure";
import {
	type PlaybackListener,
	PlayerController,
} from "@/lib/playerController";
import {
	type CaptionPick,
	type PlayerPreferences,
	startCaption,
} from "@/lib/playerPreferences";
import {
	type AudioTrackListLike,
	enableAudioTrack,
	enabledAudioTrack,
	type SidecarTextTrack,
} from "@/lib/startTracks";

/**
 * The type to hand Vidstack for a file the capability check already judged
 * playable (`lib/playback-capability.ts`).
 *
 * Vidstack reads `type` only to route a source to its `<video>` provider, and
 * routes an extension-less URL such as `/v1/files/{id}/stream` only when the
 * type is one of its `VIDEO_TYPES`; anything else -- `video/x-matroska`, or
 * no type at all -- loads no provider and plays nothing. The element itself is
 * given the URL alone and sniffs the bytes, so a type outside that set is
 * replaced by one inside it rather than passed on to be refused.
 */
export function providerType(type: string | undefined): string {
	return type && VIDEO_TYPES.has(type) ? type : "video/mp4";
}

/** What a request from the captions menu, its button or its shortcut says the
 * viewer wants, given the track it names. */
export function captionPick(
	mode: TextTrackMode,
	track: { label: string; language: string } | null | undefined,
): CaptionPick {
	if (mode !== "showing" || !track) return { kind: "off" };
	return {
		kind: "track",
		label: track.label,
		language: track.language || undefined,
	};
}

export interface VideoPlayerProps extends Omit<PlaybackListener, "onStarted"> {
	title: string;
	src: string;
	/** The file's container MIME type, as the capability check accepted it. */
	type?: string;
	poster?: string | null;
	/** Identifies one request to start somewhere: a new one restarts the same
	 * `src` at `startTime`. */
	startKey: number;
	/** Where to start, in seconds; null while that is still being asked. */
	startTime: number | null;
	/** Start playback as soon as the source can play. */
	autoPlay?: boolean;
	/** Playback began, on this audio track where the browser says which. */
	onStarted?: (audioTrackIndex: number | null) => void;
	/** The source failed, with `MediaError`'s code where there is one. */
	onError?: (mediaErrorCode: number | undefined) => void;
	/** The subtitle files beside the file (`lib/startTracks.ts`). */
	textTracks?: SidecarTextTrack[];
	/** Which of the file's audio tracks to start on, as the server named it. */
	defaultAudioTrackIndex?: number | null;
	/** Speed, volume and captions, kept from one source to the next. */
	preferences: PlayerPreferences;
	className?: string;
	/** Drawn over the picture, and so seen in fullscreen too. */
	children?: ReactNode;
}

/** Thin wrapper around Vidstack's `<MediaPlayer>` with the default video
 * layout (keyboard shortcuts, buffering states, fullscreen/PiP) -- see
 * ADR-0005 (player) and F5 in the engineering plan. Never live-transcodes:
 * `src` always points straight at a pre-existing file's direct-play stream
 * endpoint (see ADR-0004).
 *
 * One player plays every source in turn: a new `src` is loaded into the same
 * element rather than mounting another, which is what keeps fullscreen. What
 * its events mean is `PlayerController`'s. */
export function VideoPlayer({
	title,
	src,
	type,
	poster,
	startKey,
	startTime,
	autoPlay = false,
	onStarted,
	onError,
	textTracks = [],
	defaultAudioTrackIndex,
	preferences,
	className,
	children,
	...listener
}: VideoPlayerProps) {
	const player = useRef<MediaPlayerInstance>(null);
	const audioTracks = () => {
		const provider = player.current?.provider;
		return isVideoProvider(provider)
			? (provider.video as { audioTracks?: AudioTrackListLike }).audioTracks
			: undefined;
	};

	const latest = useRef<PlaybackListener>({});
	const [controller] = useState(
		() =>
			new PlayerController(
				() => player.current,
				() => latest.current,
				() => performance.now(),
			),
	);
	useEffect(() => {
		latest.current = {
			...listener,
			onStarted: () => onStarted?.(enabledAudioTrack(audioTracks())),
		};
	});
	useEffect(() => {
		controller.load({ src, startKey, startTime });
	}, [controller, src, startKey, startTime]);
	useEffect(() => () => controller.stop(), [controller]);

	const failed = useRef<(mediaErrorCode: number | undefined) => void>(() => {});
	useEffect(() => {
		failed.current = (code) => {
			controller.stop();
			onError?.(code);
		};
	});
	// Vidstack loads a file through a `<source>`, and one that will not open
	// raises `error` on that element alone: the `<video>` has no error to show
	// and Vidstack says nothing. The event does not bubble, but it can be
	// caught on its way down.
	//
	// `waiting` is taken from the element too: Vidstack passes it on 300 ms
	// late, even when playback has gone on by then.
	useEffect(() => {
		const root = player.current?.el;
		const onSourceError = (event: Event) => {
			if (event.target instanceof HTMLSourceElement) {
				failed.current(MEDIA_ERR_SRC_NOT_SUPPORTED);
			}
		};
		const onWaiting = (event: Event) => {
			if (event.target instanceof HTMLMediaElement) controller.waiting();
		};
		root?.addEventListener("error", onSourceError, true);
		root?.addEventListener("waiting", onWaiting, true);
		return () => {
			root?.removeEventListener("error", onSourceError, true);
			root?.removeEventListener("waiting", onWaiting, true);
		};
	}, [controller]);

	// Vidstack is told which subtitle to show rather than handed a `default`:
	// it keeps the first default it sees across sources.
	const caption = startCaption(textTracks, preferences.captionPick)?.id;
	useEffect(() => {
		const list = player.current?.textTracks;
		if (!list || caption === undefined) return;
		const show = () => {
			const track = list.getById(caption);
			if (track && track.mode !== "showing") track.mode = "showing";
		};
		show();
		list.addEventListener("add", show);
		return () => list.removeEventListener("add", show);
	}, [caption]);

	return (
		<MediaPlayer
			ref={player}
			title={title}
			src={{ src, type: providerType(type) } as PlayerSrc}
			autoPlay={autoPlay}
			storage={preferences}
			// The subtitle files are session-authenticated, and Vidstack fetches
			// a `<Track>` with `credentials: "include"` only under
			// `use-credentials`; with no `crossOrigin` it sends them only to its
			// own origin, so where the app and the server are on different
			// origins (the compose deployment, local dev) the cookie never goes
			// and the server-named subtitle never shows. The server's CORS policy
			// allows credentials for the origins it names (`cors_policy`), which
			// also covers the stream and poster this puts in CORS mode.
			crossOrigin="use-credentials"
			playsInline
			className={className}
			onLoadedMetadata={() =>
				enableAudioTrack(audioTracks(), defaultAudioTrackIndex)
			}
			onMediaTextTrackChangeRequest={({ index, mode }) => {
				preferences.captionPick = captionPick(
					mode,
					player.current?.textTracks[index],
				);
			}}
			onCanPlay={() => controller.canPlay()}
			onPlay={() => controller.play()}
			onPlaying={() => controller.playing()}
			onPause={() => controller.pause()}
			onSeeking={() => controller.seeking()}
			onSeeked={() => controller.seeked()}
			onTimeUpdate={() => controller.timeUpdate()}
			onEnded={() => controller.ended()}
			onError={(detail) => failed.current(detail.code)}
		>
			<MediaProvider>
				{poster && <Poster className="vds-poster" src={poster} alt={title} />}
				{textTracks.map((track) => (
					<Track
						key={track.id}
						id={track.id}
						src={track.src}
						type={track.type}
						kind="subtitles"
						label={track.label}
						language={track.language}
					/>
				))}
			</MediaProvider>
			<DefaultVideoLayout icons={defaultLayoutIcons} />
			{children}
		</MediaPlayer>
	);
}

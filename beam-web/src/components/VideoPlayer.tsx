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
import {
	type ReactNode,
	type SyntheticEvent,
	useEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import { isMetered } from "@/lib/linkSpeed";
import {
	type Caption,
	MatroskaPlayback,
	type RefusedTracks,
} from "@/lib/matroska/playback";
import type { MatroskaFile } from "@/lib/matroska/protocol";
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
	type Chapter,
	chapterTrack,
	type PreviewImage,
} from "@/lib/scrubPreviews";
import {
	type AudioTrackListLike,
	type EmbeddedTextTrack,
	enableAudioTrack,
	enabledAudioTrack,
	type SidecarTextTrack,
} from "@/lib/startTracks";
import { cn } from "@/lib/utils";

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
	/** The file, where the browser cannot open it itself and gets it repackaged
	 * (`lib/matroska/`). `src` still names it. */
	matroska?: Omit<MatroskaFile, "url"> | null;
	/** Which audio track of a repackaged file to play. */
	audioIndex?: number | null;
	/** The browser refused that one, and plays this one. */
	onAudioIndexChange?: (audioIndex: number | null) => void;
	/** A read of a repackaged file failed and is being tried again. */
	onReadFailed?: (isVisible: boolean) => void;
	/** Its reads go through again. */
	onReadsGoOn?: () => void;
	/** The demuxer cannot read these tracks of a repackaged file. */
	onRefusedTracks?: (refused: RefusedTracks) => void;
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
	/** The subtitle files beside the file, and those inside a repackaged one
	 * (`lib/startTracks.ts`). */
	textTracks?: (SidecarTextTrack | EmbeddedTextTrack)[];
	/** Which of the file's audio tracks to start on, as the server named it. */
	defaultAudioTrackIndex?: number | null;
	/** Speed, volume and captions, kept from one source to the next. */
	preferences: PlayerPreferences;
	/** The file's chapters, marked on the seek bar and listed in a menu. */
	chapters?: readonly Chapter[] | null;
	/** The pictures to show while the viewer looks for a moment. None is fetched
	 * before they reach for the seek bar. */
	previews?: PreviewImage[] | null;
	/** Told of the media element, for what its events do not cover. */
	onVideo?: (video: HTMLVideoElement | null) => void;
	/** Told of what feeds the element a repackaged file, and of its end. */
	onMatroskaPlayback?: (playback: MatroskaPlayback | null) => void;
	className?: string;
	/** Drawn over the picture, and so seen in fullscreen too. */
	children?: ReactNode;
}

/** Thin wrapper around Vidstack's `<MediaPlayer>` with the default video
 * layout (keyboard shortcuts, buffering states, fullscreen/PiP) -- see
 * ADR-0005 (player) and F5 in the engineering plan. Never live-transcodes:
 * `src` always points straight at a pre-existing file's direct-play stream
 * endpoint (see ADR-0004). Where the browser cannot open that file's container,
 * the element is given the same file through Media Source Extensions instead
 * (ADR-0025); `src` stays its name.
 *
 * One player plays every source in turn: a new `src` is loaded into the same
 * element rather than mounting another, which is what keeps fullscreen. What
 * its events mean is `PlayerController`'s. */
export function VideoPlayer({
	title,
	src,
	type,
	matroska = null,
	audioIndex = null,
	onAudioIndexChange,
	onReadFailed,
	onReadsGoOn,
	onRefusedTracks,
	poster,
	startKey,
	startTime,
	autoPlay = false,
	onStarted,
	onError,
	textTracks = [],
	defaultAudioTrackIndex,
	preferences,
	chapters,
	previews,
	onVideo,
	onMatroskaPlayback,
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
			onStarted: () =>
				onStarted?.(matroska ? audioIndex : enabledAudioTrack(audioTracks())),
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

	const [playback, setPlayback] = useState<MatroskaPlayback | null>(null);
	const captions = useRef<Caption[]>([]);
	const showCaption = useRef<(caption: Caption) => void>(() => {});
	const playedAudio = useRef<(audioIndex: number | null) => void>(() => {});
	const readFailed = useRef<(isVisible: boolean) => void>(() => {});
	const readsGoOn = useRef(() => {});
	const refusedTracks = useRef<(refused: RefusedTracks) => void>(() => {});
	useEffect(() => {
		readFailed.current = (isVisible) => onReadFailed?.(isVisible);
		readsGoOn.current = () => onReadsGoOn?.();
		refusedTracks.current = (refused) => onRefusedTracks?.(refused);
		playedAudio.current = (played) => {
			if (played !== audioIndex) onAudioIndexChange?.(played);
		};
		showCaption.current = (caption) => {
			const track = textTracks.find(
				(track) =>
					"subtitleIndex" in track &&
					track.subtitleIndex === caption.subtitleIndex,
			);
			if (!track) return;
			const cue = new VTTCue(caption.start, caption.end, caption.text);
			// Vidstack leaves out a cue whose id it has: reading the same
			// stretch again brings the same subtitles.
			cue.id = `${caption.start}/${caption.end}/${caption.text}`;
			player.current?.textTracks.getById(track.id)?.addCue(cue);
		};
	});
	useEffect(() => {
		onMatroskaPlayback?.(playback);
	}, [playback, onMatroskaPlayback]);
	const isRepackaged = matroska !== null;
	const sizeBytes = matroska?.sizeBytes ?? 0;
	const durationSecs = matroska?.durationSecs ?? null;
	const firstAudioIndex = useRef(audioIndex);
	useEffect(() => {
		firstAudioIndex.current = audioIndex;
		playback?.selectAudio(audioIndex);
	}, [playback, audioIndex]);
	useEffect(() => {
		if (!isRepackaged) return;
		captions.current = [];
		const playback = new MatroskaPlayback(
			{ url: src, sizeBytes, durationSecs },
			firstAudioIndex.current,
			() => player.current?.el?.querySelector("video") ?? null,
			{
				onCaption: (caption) => {
					captions.current.push(caption);
					showCaption.current(caption);
				},
				onRefusedTracks: (refused) => refusedTracks.current(refused),
				onAudioTrack: (played) => playedAudio.current(played),
				onDrawnSubtitle: setDrawnIndex,
				onReadFailed: (isVisible) => readFailed.current(isVisible),
				onReadsGoOn: () => readsGoOn.current(),
				onError: (code) => failed.current(code),
			},
			isMetered(),
		);
		setPlayback(playback);
		return () => {
			playback.destroy();
			setPlayback(null);
			setDrawnIndex(null);
		};
	}, [isRepackaged, src, sizeBytes, durationSecs]);
	// A track that is drawn is one of the player's like any other, to be chosen
	// in its menu; what differs is who shows it.
	const canvasHost = useRef<HTMLDivElement>(null);
	const [shownId, setShownId] = useState<string | null>(null);
	const [drawnIndex, setDrawnIndex] = useState<number | null>(null);
	useEffect(() => {
		const list = player.current?.textTracks;
		if (!list || !isRepackaged) return;
		const update = () => setShownId(list.selected?.id ?? null);
		update();
		const events = ["mode-change", "add", "remove"] as const;
		for (const event of events) list.addEventListener(event, update);
		return () => {
			for (const event of events) list.removeEventListener(event, update);
			setShownId(null);
		};
	}, [isRepackaged]);
	const shown = textTracks.find((track) => track.id === shownId);
	const toDraw =
		shown && "drawn" in shown && shown.drawn ? shown.subtitleIndex : null;
	useEffect(() => {
		playback?.drawSubtitle(toDraw, canvasHost.current);
	}, [playback, toDraw]);
	// The player makes a new track where one's name changes, without the cues
	// the old one had.
	useEffect(() => {
		const list = player.current?.textTracks;
		if (!list || !isRepackaged) return;
		const fill = () => {
			for (const caption of captions.current) showCaption.current(caption);
		};
		list.addEventListener("add", fill);
		return () => list.removeEventListener("add", fill);
	}, [isRepackaged]);

	// What the element was last given stays until there is something else to
	// give it: with nothing in between, the player would let go of the element,
	// and of fullscreen with it.
	const [given, setGiven] = useState<string | undefined>(
		isRepackaged ? undefined : src,
	);
	const next = isRepackaged ? playback?.src : src;
	if (next !== undefined && next !== given) setGiven(next);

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

	// The library fetches the first sheet as soon as it has the pictures, so it
	// gets them once the viewer reaches for the seek bar and not before: a film
	// nobody seeks in costs nothing.
	const [soughtSrc, setSoughtSrc] = useState<string | null>(null);
	const reachForSeekBar = ({ target }: SyntheticEvent) => {
		if (target instanceof Element && target.closest(".vds-time-slider")) {
			setSoughtSrc(src);
		}
	};
	const chapterCues = useMemo(
		() => (chapters?.length ? chapterTrack(chapters) : null),
		[chapters],
	);

	return (
		<MediaPlayer
			ref={player}
			onPointerOver={reachForSeekBar}
			onPointerDown={reachForSeekBar}
			onFocus={reachForSeekBar}
			onProviderChange={(provider) =>
				onVideo?.(isVideoProvider(provider) ? provider.video : null)
			}
			title={title}
			src={
				given === undefined
					? undefined
					: ({ src: given, type: providerType(type) } as PlayerSrc)
			}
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
			className={cn(
				className,
				// Drawn, it is not to be written as well.
				drawnIndex !== null && "[&_.vds-captions]:invisible",
			)}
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
						{...("src" in track && { src: track.src, type: track.type })}
						kind="subtitles"
						label={track.label}
						language={track.language}
					/>
				))}
				{chapterCues && (
					<Track
						key={`${src}#chapters`}
						kind="chapters"
						label="Chapters"
						type="json"
						content={chapterCues}
						default
					/>
				)}
			</MediaProvider>
			<div
				ref={canvasHost}
				data-testid="drawn-subtitles"
				className="pointer-events-none absolute inset-0"
			/>
			<DefaultVideoLayout
				icons={defaultLayoutIcons}
				thumbnails={soughtSrc === src ? (previews ?? null) : null}
				// These hand the receiver the address the page plays from, which
				// opens only with this browser's cookie. The page has a button of
				// its own (`hooks/useCasting.ts`).
				slots={{ airPlayButton: null, googleCastButton: null }}
			/>
			{children}
		</MediaPlayer>
	);
}

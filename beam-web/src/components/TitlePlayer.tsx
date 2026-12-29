import { queryOptions, useQuery, useQueryClient } from "@tanstack/react-query";
import { Activity, Cast, Download, RefreshCw, Users } from "lucide-react";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import type { components } from "@/api.gen";
import { OpenElsewhere } from "@/components/OpenElsewhere";
import { copyStats, PlaybackStats } from "@/components/PlaybackStats";
import { Button } from "@/components/ui/button";
import { VideoPlayer } from "@/components/VideoPlayer";
import { env } from "@/env";
import { useAuth } from "@/hooks/auth";
import { canCast, useCasting } from "@/hooks/useCasting";
import { useNativeCaptions } from "@/hooks/useNativeCaptions";
import { usePlaybackBeacon } from "@/hooks/usePlaybackBeacon";
import { usePlaybackRecovery } from "@/hooks/usePlaybackRecovery";
import { useRoomPlayer } from "@/hooks/useWatchTogether";
import { apiClient } from "@/lib/apiClient";
import { isMetered, linkSpeed, linkSpeedWhilePlaying } from "@/lib/linkSpeed";
import { canDrawSubtitles } from "@/lib/matroska/drawnSubtitles";
import type { MatroskaPlayback, RefusedTracks } from "@/lib/matroska/playback";
import {
	formatBitRate,
	joinDetails,
	neededSpeed,
	sourceDetails,
	sourceLabel,
} from "@/lib/mediaLabels";
import {
	type AudioChoice,
	type AudioPick,
	audioChoices,
	browserTypeSupport,
	chooseSource,
	decodesEfficiently,
	decodingQualities,
	downgradeMessage,
	isCarried,
	type SourceVerdict,
	selectDowngrade,
	softwareDecodeDetail,
	startAudio,
} from "@/lib/playback-capability";
import {
	diagnosePlaybackFailure,
	type PlaybackFailure,
} from "@/lib/playbackFailure";
import {
	carryPosition,
	linkedPoint,
	type PartPosition,
	partAbsoluteMs,
	partLocate,
	partsOf,
	type ResumeState,
	resumePoint,
} from "@/lib/playbackResume";
import {
	bufferedTo,
	type PlaybackStatsInput,
	playbackStats,
	type Stalls,
} from "@/lib/playbackStats";
import {
	createTelemetryRecorder,
	type SwitchTrigger,
} from "@/lib/playbackTelemetry";
import {
	PlayerPreferences,
	readAutoplayNext,
	readSkipModes,
	writeAutoplayNext,
} from "@/lib/playerPreferences";
import { NextEpisode, preloadStep } from "@/lib/preload";
import { apiError } from "@/lib/problem";
import { isSuperseded } from "@/lib/progressQueue";
import { progressReporterFor } from "@/lib/progressReporter";
import { browserReceiver, receiverSource } from "@/lib/receiver";
import { previewImages } from "@/lib/scrubPreviews";
import { type SkipModes, SkipMonitor, type SkipOffer } from "@/lib/skipMarkers";
import {
	type AudioTrackListLike,
	embeddedTextTracks,
	enabledAudioTrack,
	imageSubtitles,
	languageName,
	refusedSubtitles,
	sidecarTextTracks,
	unofferedSubtitles,
} from "@/lib/startTracks";
import { formatDuration } from "@/lib/utils";
import type { WatchParty } from "@/lib/watchTogether";

type EpisodeMetadata = components["schemas"]["EpisodeMetadata"];
type MediaSource = components["schemas"]["MediaSource"];
type UserTitleState = components["schemas"]["UserTitleState"];

/** A movie's or a show's detail document; null where the viewer has none. */
export const mediaQueryOptions = (mediaId: string) =>
	queryOptions({
		queryKey: ["media", mediaId],
		queryFn: async (): Promise<
			components["schemas"]["MediaMetadata"] | null
		> => {
			const { data, error, response } = await apiClient.GET("/v1/media/{id}", {
				params: { path: { id: mediaId } },
				credentials: "include",
			});
			if (response.status === 404) return null;
			if (error) throw apiError(error, "Failed to load media metadata");
			return data ?? null;
		},
	});

/** A title's playable versions. `titleId` is a movie's or an episode's: media
 * can have several pre-existing files, and one is picked rather than
 * transcoded (ADR-0004). */
export const sourcesQueryOptions = (titleId: string) =>
	queryOptions({
		queryKey: ["media", titleId, "sources"],
		queryFn: async (): Promise<MediaSource[]> => {
			const { data, error, response } = await apiClient.GET(
				"/v1/media/{id}/sources",
				{
					params: { path: { id: titleId } },
					credentials: "include",
				},
			);
			if (response.status === 404 || response.status === 400) return [];
			if (error) throw apiError(error, "Failed to load media sources");
			return data.items;
		},
		// Long enough that the sources fetched just before an episode is played
		// are not fetched again as it starts.
		staleTime: 30_000,
	});

function absoluteUrl(path: string): string {
	return path.startsWith("http") ? path : `${env.C_STREAM_SERVER_URL}${path}`;
}

/** Where in which source playback was put, by the resume point or since. */
interface Placement {
	sourceId: string;
	partIndex: number;
	/** Seconds into the part; null while the resume point is being asked. */
	startSecs: number | null;
	/** The resume point it came from, for the notice that says so. */
	resumedFromSecs: number | null;
}

/** What has happened since a title was opened. */
interface Session {
	titleId: string;
	/** Raised by every request to start somewhere, across titles. */
	startKey: number;
	/** How many of those were a room moving the film (ADR-0028), which is no
	 * request of the viewer's: a failure under way is still theirs. */
	roomMoves: number;
	/** Raised by a retry, which needs a new media element: the same `src` is
	 * not loaded twice. */
	attempt: number;
	/** Raised by a recovery, which keeps the element, and fullscreen with it:
	 * it is given the same address under another fragment. */
	reloads: number;
	/** Where playback was put; null until it begins there, so that a better
	 * source or resume point can still be chosen. */
	placement: Placement | null;
	/** The source playback began in, or was moved to, before its resume point
	 * was known: a refined choice must not swap the file out from under the
	 * viewer, and the resume point still applies to it when it arrives. */
	heldSourceId: string | null;
	/** Whether a source put in the player plays by itself. */
	autoPlay: boolean;
	/** The viewer chose the version, so stalls do not change it. */
	isPinned: boolean;
	/** The switch to a lighter version that can still be undone. */
	downgrade: { fromSourceId: string; message: string } | null;
	/** Sources already stepped down from once. */
	downgradedFrom: readonly string[];
	failure: PlaybackFailure | null;
	failedSourceIds: readonly string[];
	/** The title ended and the next episode waits to be asked for. */
	isOfferingNext: boolean;
}

function openSession(
	titleId: string,
	autoPlay: boolean,
	previous?: Session,
): Session {
	return {
		titleId,
		startKey: (previous?.startKey ?? 0) + 1,
		roomMoves: previous?.roomMoves ?? 0,
		attempt: previous?.attempt ?? 0,
		reloads: 0,
		placement: null,
		heldSourceId: null,
		autoPlay,
		isPinned: false,
		downgrade: null,
		downgradedFrom: [],
		failure: null,
		failedSourceIds: [],
		isOfferingNext: false,
	};
}

/** An automatic skip this close to where it lands has been made already. */
const SKIP_MARGIN_SECS = 1;

/** The viewer's settings for a room: to skip by itself would take everyone
 * along. */
function askingFirst(modes: SkipModes): SkipModes {
	const ask = (mode: SkipModes[keyof SkipModes]) =>
		mode === "automatic" ? "button" : mode;
	const { recap, intro, credits, preview } = modes;
	return {
		recap: ask(recap),
		intro: ask(intro),
		credits: ask(credits),
		preview: ask(preview),
	};
}

const NO_STALLS: Stalls = { count: 0, totalMs: 0, causes: {} };

const NONE_REFUSED: RefusedTracks = { audio: new Map(), subtitles: new Map() };

export interface TitlePlayerProps {
	/** The movie or episode to play. */
	titleId: string;
	/** The movie or show whose page this is. */
	mediaId: string;
	title: string;
	posterUrl: string | null;
	/** What the server holds of the viewer's place in the title. */
	state: UserTitleState | null;
	/** Whether `state` is current, rather than cached while it is asked again. */
	isStateSettled: boolean;
	/** The file a link named, if any. It may be a later part of a source. */
	requestedFileId: string | null;
	/** Whether the title was opened to play at once. */
	autoPlay: boolean;
	/** Whether the title is an episode. */
	isEpisode: boolean;
	next: Pick<
		EpisodeMetadata,
		"id" | "episode_number" | "title" | "user_state"
	> | null;
	onPlayNext: () => void;
	/** The room this is watched in, which says where the film is and whether it
	 * plays (ADR-0028). The same one for as long as this is mounted, or null
	 * once it has ended and the viewer goes on alone. */
	party?: WatchParty | null;
	/** Start a room at this many seconds into the title. Not offered without. */
	onWatchTogether?: (positionSecs: number) => void;
}

/**
 * Plays one title, and the next one after it: it stays mounted across a
 * show's episodes, with the one player inside it, so speed, captions and
 * fullscreen carry over.
 */
export function TitlePlayer({
	titleId,
	mediaId,
	title,
	posterUrl,
	state,
	isStateSettled,
	requestedFileId,
	autoPlay,
	isEpisode,
	next,
	onPlayNext,
	party = null,
	onWatchTogether,
}: TitlePlayerProps) {
	const { user } = useAuth();
	const userId = user?.id ?? null;
	const [preferences] = useState(() => new PlayerPreferences());
	const [telemetry] = useState(createTelemetryRecorder);
	const [autoplaysNext, setAutoplaysNext] = useState(readAutoplayNext);

	/** What the viewer picked in the audio menu, kept across episodes. */
	const [audioPick, setAudioPick] = useState<AudioPick | null>(null);
	/** The audio track the player had to play instead, and in which file. */
	const [audioPlayed, setAudioPlayed] = useState<{
		fileId: string;
		index: number | null;
	} | null>(null);

	/** What the demuxer cannot read, and in which file. */
	const [refusedTracks, setRefusedTracks] = useState<
		(RefusedTracks & { fileId: string }) | null
	>(null);

	const [session, setSession] = useState(() => openSession(titleId, autoPlay));
	if (session.titleId !== titleId) {
		setSession(openSession(titleId, autoPlay, session));
	}

	/** Where the room was as this opened. It has moved on by the time the film
	 * can play, and the party sees to that. */
	const [roomOpeningSecs] = useState(() => party?.positionSecs() ?? null);
	/** Seconds into the part playing; null until the player has said. */
	const position = useRef<number | null>(null);
	const isPlaying = useRef(false);
	/** Whether playback has begun since it was last put somewhere. */
	const hasStarted = useRef(false);
	// biome-ignore lint/correctness/useExhaustiveDependencies: these describe the title before, whichever it was.
	useEffect(() => {
		position.current = null;
		isPlaying.current = false;
	}, [titleId]);

	const {
		data: sources,
		error: sourcesError,
		refetch: refetchSources,
		isFetching: sourcesFetching,
	} = useQuery(sourcesQueryOptions(titleId));

	const canPlay = useMemo(() => browserTypeSupport(), []);
	// How smoothly and power-efficiently this browser decodes each playable
	// source. The answer is asynchronous, so the choice is made from the
	// synchronous verdicts first and refined once it arrives; where
	// `navigator.mediaCapabilities` does not exist it is an empty map.
	const verdicts = useMemo(
		() => chooseSource(sources ?? [], canPlay, null).verdicts,
		[sources, canPlay],
	);
	const { data: qualities } = useQuery({
		queryKey: [
			"media",
			titleId,
			"decoding-quality",
			sources?.map((s) => s.file_id),
		],
		queryFn: () => decodingQualities(sources ?? [], verdicts),
		enabled: !!sources && sources.length > 0,
		// A property of this browser and these files, which does not change
		// while the page is open.
		staleTime: Number.POSITIVE_INFINITY,
	});

	// Timed before the first film and not during one, whose bytes it would take.
	const [firstTitleId] = useState(titleId);
	const [allowsMeasuring, setAllowsMeasuring] = useState(false);
	const playable = (sources ?? []).filter(
		(s) => verdicts.get(s.file_id)?.playable === true,
	);
	const link = useQuery({
		queryKey: ["link-speed", titleId, allowsMeasuring],
		queryFn: () =>
			titleId === firstTitleId || allowsMeasuring
				? linkSpeed(allowsMeasuring || !isMetered())
				: linkSpeedWhilePlaying(),
		// With one version there is nothing to choose.
		enabled: playable.length > 1,
		staleTime: Number.POSITIVE_INFINITY,
		gcTime: 0,
	});
	const linkBps = link.data ?? null;
	const isMeasuringFirst =
		link.isLoading && titleId === firstTitleId && !allowsMeasuring;

	// Where the viewer stopped: the position this browser has yet to deliver,
	// unless the server has heard of the title since, else the server's own.
	const saved = useMemo((): ResumeState | null => {
		const unsent = progressReporterFor(userId)?.pending(titleId);
		if (!unsent || isSuperseded(unsent, state?.last_played_at)) return state;
		return {
			position_secs: unsent.positionSecs,
			duration_secs: unsent.durationSecs,
			last_file_id: unsent.fileId,
		};
	}, [userId, titleId, state]);

	const choice = useMemo(
		() =>
			chooseSource(
				sources ?? [],
				canPlay,
				session.placement?.sourceId ??
					session.heldSourceId ??
					requestedFileId ??
					(saved && saved.position_secs > 0
						? (saved.last_file_id ?? null)
						: null),
				qualities,
				session.placement || session.heldSourceId ? null : linkBps,
			),
		[
			sources,
			canPlay,
			session.placement,
			session.heldSourceId,
			requestedFileId,
			saved,
			qualities,
			linkBps,
		],
	);
	const [element, setElement] = useState<HTMLVideoElement | null>(null);
	const nativeCaptions = useNativeCaptions(element);
	const [isCasting, setIsCasting] = useState(false);
	/** Off until asked for, and kept from one episode to the next. */
	const [isStatsOpen, setIsStatsOpen] = useState(false);
	const [matroska, setMatroska] = useState<MatroskaPlayback | null>(null);
	const [stalls, setStalls] = useState<Stalls>(NO_STALLS);
	const [stallsFileId, setStallsFileId] = useState<string | null>(null);
	// A television gets the file as it is, so one the browser opens only
	// repackaged is no use to it.
	const castSource = useMemo(
		() =>
			receiverSource(
				(sources ?? []).filter((s) => {
					const verdict = verdicts.get(s.file_id);
					return verdict?.playable === true && !verdict.isRepackaged;
				}),
				choice.chosen?.file_id ?? null,
				browserReceiver(),
			),
		[sources, verdicts, choice.chosen],
	);
	const source = (isCasting && castSource) || choice.chosen;
	const parts = source ? partsOf(source) : [];
	const opening = source && openingIn(source);
	const openingSecs = opening && opening.at.offsetMs / 1000;
	const placement: Placement | null =
		session.placement ??
		(source &&
			opening && {
				sourceId: source.file_id,
				partIndex: opening.at.index,
				startSecs: isStateSettled ? openingSecs : null,
				resumedFromSecs:
					isStateSettled && opening.isResuming ? openingSecs : null,
			});
	const partIndex = placement?.partIndex ?? 0;
	const part = parts[partIndex] ?? null;
	const sourceId = source?.file_id ?? null;
	const fileId = part?.file_id ?? null;
	const streamUrl = part ? absoluteUrl(part.stream_url) : null;
	// Counted per file, and so kept when the same one is loaded again.
	if (stallsFileId !== fileId) {
		setStallsFileId(fileId);
		setStalls(NO_STALLS);
	}
	const previews = useMemo(
		() => (part?.trickplay ? previewImages(part.trickplay, absoluteUrl) : null),
		[part?.trickplay],
	);

	const { report, flush, discard } = usePlaybackBeacon(userId);
	// Another episode was picked: the place in this one is kept.
	// biome-ignore lint/correctness/useExhaustiveDependencies: run as the title changes.
	useEffect(() => () => flush(), [titleId, flush]);

	useEffect(() => {
		const leaving = () => void telemetry.flush({ keepalive: true });
		const hidden = () => {
			if (document.visibilityState === "hidden") leaving();
		};
		window.addEventListener("pagehide", leaving);
		document.addEventListener("visibilitychange", hidden);
		return () => {
			window.removeEventListener("pagehide", leaving);
			document.removeEventListener("visibilitychange", hidden);
			void telemetry.flush();
		};
	}, [telemetry]);

	const begun = useRef<{ titleId: string; sourceId: string } | null>(null);
	useEffect(() => {
		if (!sourceId || !fileId) return;
		const before = begun.current;
		if (before?.titleId === titleId && before.sourceId === sourceId) {
			telemetry.partChanged(fileId);
		} else {
			telemetry.begin(fileId);
		}
		begun.current = { titleId, sourceId };
	}, [telemetry, titleId, sourceId, fileId]);

	// Sources came back and not one of them plays in this browser.
	const nothingPlayable = !!sources && sources.length > 0 && source === null;
	const rejectedTitle = useRef<string | null>(null);
	useEffect(() => {
		if (!nothingPlayable || rejectedTitle.current === titleId) return;
		rejectedTitle.current = titleId;
		const primary = primarySource(sources);
		const verdict = primary && verdicts.get(primary.file_id);
		if (!verdict || verdict.playable) return;
		telemetry.rejected(primary.file_id, verdict.reason);
		void telemetry.flush();
	}, [nothingPlayable, telemetry, titleId, sources, verdicts]);

	const queryClient = useQueryClient();
	// biome-ignore lint/correctness/useExhaustiveDependencies: what the server holds of the next episode is only a hint of its version.
	const upcoming = useMemo(
		() =>
			next &&
			new NextEpisode(async () => {
				const sources = await queryClient.fetchQuery(
					sourcesQueryOptions(next.id),
				);
				const { verdicts } = chooseSource(sources, canPlay, null);
				const { position_secs, last_file_id } = next.user_state;
				const { chosen } = chooseSource(
					sources,
					canPlay,
					position_secs > 0 ? (last_file_id ?? null) : null,
					await decodingQualities(sources, verdicts),
					linkSpeedWhilePlaying(),
				);
				return chosen && absoluteUrl(partsOf(chosen)[0].stream_url);
			}),
		[next?.id, queryClient, canPlay],
	);
	useEffect(() => () => upcoming?.drop(), [upcoming]);

	/** Which load a failure belongs to: by the time it has been looked into,
	 * the viewer may have moved on. */
	const load = `${session.startKey}/${session.attempt}/${fileId}`;
	const currentLoad = useRef(load);
	const askedAtMs = useRef(0);
	const [startMs, setStartMs] = useState<number | null>(null);
	useEffect(() => {
		currentLoad.current = load;
		askedAtMs.current = performance.now();
	}, [load]);
	/** The same, but for a room moving the film within the file. */
	const viewing = `${session.startKey - session.roomMoves}/${session.attempt}/${fileId}`;
	const currentViewing = useRef(viewing);
	useEffect(() => {
		currentViewing.current = viewing;
		hasStarted.current = false;
	}, [viewing]);

	function patch(changes: Partial<Session>) {
		setSession((current) => ({ ...current, ...changes }));
	}

	/** Where a version starts when the viewer has not moved: where they
	 * stopped, else the part a link named, unless the title was played before
	 * and so starts again from its beginning. */
	function openingIn(version: MediaSource): {
		at: PartPosition;
		isResuming: boolean;
	} {
		if (roomOpeningSecs !== null) {
			const at = partLocate(partsOf(version), roomOpeningSecs * 1000);
			return { at, isResuming: false };
		}
		const resume = resumePoint(sources ?? [], version, saved);
		if (resume) return { at: resume, isResuming: true };
		const linkedFileId = saved?.last_file_id ? null : requestedFileId;
		return {
			at: linkedPoint(sources ?? [], version, linkedFileId),
			isResuming: false,
		};
	}

	/** Where the viewer is in the source playing; null while where they stopped
	 * is still being asked. */
	function here(): PartPosition | null {
		const secs = position.current ?? placement?.startSecs ?? null;
		return secs === null ? null : { index: partIndex, offsetMs: secs * 1000 };
	}

	/** Whether the viewer has it playing, or asked for it and is waiting. */
	function wantsPlay(): boolean {
		return isPlaying.current || (session.autoPlay && !hasStarted.current);
	}

	/** Put playback somewhere else; at null, wherever the title turns out to
	 * have been left. */
	function jump(
		to: MediaSource,
		at: PartPosition | null,
		changes: Partial<Session> & Pick<Session, "autoPlay">,
	) {
		position.current = null;
		// Another file starts at its beginning without a seek.
		const isInPlace = to.file_id === sourceId && at?.index === partIndex;
		if (!isInPlace || changes.roomMoves === undefined) {
			hasStarted.current = false;
		}
		expectSeek(
			at && (isInPlace || at.offsetMs > 0) ? at.offsetMs / 1000 : null,
		);
		if (changes.reloads === undefined) recovery.recovered();
		patch({
			startKey: session.startKey + 1,
			placement: at && {
				sourceId: to.file_id,
				partIndex: at.index,
				startSecs: at.offsetMs / 1000,
				resumedFromSecs: null,
			},
			heldSourceId: to.file_id,
			failure: null,
			isOfferingNext: false,
			...changes,
		});
	}

	/** Seconds into the title, `fileSecs` into the part playing. */
	const titleSecs = (fileSecs: number) =>
		partAbsoluteMs(parts, partIndex, fileSecs * 1000) / 1000;
	const { expectSeek } = useRoomPlayer(party, element, {
		positionSecs: (video) => titleSecs(video.currentTime),
		durationSecs: (video) => {
			const last = parts.length - 1;
			const lastSecs =
				partIndex === last && Number.isFinite(video.duration)
					? video.duration
					: parts[last]?.duration_secs;
			return lastSecs == null
				? null
				: partAbsoluteMs(parts, last, lastSecs * 1000) / 1000;
		},
		fileSecs: (secs) => {
			const at = partLocate(parts, secs * 1000);
			return at.index === partIndex ? at.offsetMs / 1000 : null;
		},
		goTo: (secs) => {
			if (!source) return;
			// The room moving on mends no connection: a recovery under way goes
			// on, and loads the film again where the room then is.
			jump(source, partLocate(parts, secs * 1000), {
				autoPlay: wantsPlay(),
				reloads: session.reloads,
				roomMoves: session.roomMoves + 1,
			});
		},
		onHeld: () => recovery.recovered(),
		hasFailed: session.failure !== null,
	});
	// The start this opens at is the page's doing too.
	const openingFileSecs = session.placement === null ? openingSecs : null;
	// biome-ignore lint/correctness/useExhaustiveDependencies: each file that is opened there is put there.
	useEffect(() => {
		if (openingFileSecs) expectSeek(openingFileSecs);
	}, [openingFileSecs, fileId, expectSeek]);

	const { recovery, isReconnecting } = usePlaybackRecovery({
		url: streamUrl,
		video: element,
		reload: () => {
			if (!source) return false;
			if (matroska?.readAgain()) return true;
			// The room may be holding everyone for this very player, which is then
			// paused and yet to play.
			const autoPlay = wantsPlay() || (party?.wantsPlay ?? false);
			jump(source, here(), { autoPlay, reloads: session.reloads + 1 });
			return autoPlay;
		},
		isHeld: () => party?.isHeld ?? false,
		stop: fail,
	});

	// biome-ignore lint/correctness/useExhaustiveDependencies: run as the title changes.
	useEffect(() => () => recovery.recovered(), [titleId, recovery]);

	const casting = useCasting({
		video: element,
		isCasting,
		onCastingChange: setIsCasting,
		fileId: castSource && fileId,
		onSwap: () => {
			if (source) jump(source, here(), { autoPlay: wantsPlay() });
		},
	});
	const cannotCast = isCasting && !!sources && !castSource;
	const stopCasting = casting.stop;
	useEffect(() => {
		if (cannotCast) stopCasting("There is no version of this to cast.");
	}, [cannotCast, stopCasting]);
	const castUrl =
		casting.grant?.fileId === fileId ? casting.grant?.url : undefined;
	// The next file waits for its own grant, while the television keeps the
	// address it has: one from this page's session would open nothing there.
	const isAwaitingGrant = casting.isConnected && castUrl === undefined;

	function startCasting() {
		if (castSource) switchTo(castSource, "manual");
		casting.start();
	}

	const [skipModes] = useState(() =>
		party ? askingFirst(readSkipModes()) : readSkipModes(),
	);
	const [skips] = useState(() => new SkipMonitor());
	const markers = part?.markers;
	useEffect(() => {
		skips.load(markers ?? [], skipModes);
	}, [skips, markers, skipModes]);
	/** The skip on offer, and the load it was offered in. */
	const [offer, setOffer] = useState<(SkipOffer & { load: string }) | null>(
		null,
	);
	/** The load whose first position has come: where a start part of the way in
	 * lands is somewhere the viewer was put, not somewhere playback reached. */
	const arrivedLoad = useRef<string | null>(null);
	/** The start to come is a skip's, after which playback simply goes on. */
	const isSkipping = useRef(false);

	const verdict = source && choice.verdicts.get(source.file_id);
	const isRepackaged = verdict?.playable === true && !!verdict.isRepackaged;
	const isLastPart = partIndex >= parts.length - 1;

	/** Where in this file a skip lands. With a next episode, that is the end
	 * itself, so that the file ends and what follows is offered. */
	function landingSecs(offer: SkipOffer, durationSecs: number | null): number {
		const end = durationSecs ?? Number.POSITIVE_INFINITY;
		return offer.reachesEnd && isLastPart && next
			? end
			: Math.min(offer.endMs / 1000, end);
	}

	/** Go past the span on offer. One that runs to the end goes on to what
	 * follows this file, where something does and is to play by itself or was
	 * asked for. */
	function skip(
		offer: SkipOffer,
		durationSecs: number | null,
		isAsked: boolean,
	) {
		if (!source) return;
		setOffer(null);
		if (party) {
			party.seekTo(titleSecs(landingSecs(offer, durationSecs)));
			return;
		}
		const goesOn = !isLastPart || (next && (isAsked || autoplaysNext));
		if (offer.reachesEnd && goesOn) {
			if (isLastPart && isAsked) {
				finish(durationSecs ?? 0);
				onPlayNext();
			} else {
				handleEnded(durationSecs ?? 0);
			}
			return;
		}
		const endSecs = landingSecs(offer, durationSecs);
		jump(
			source,
			{ index: partIndex, offsetMs: endSecs * 1000 },
			{ autoPlay: wantsPlay() },
		);
		isSkipping.current = true;
		reportPosition(endSecs, durationSecs, true);
	}

	/** Play another version from the same moment. */
	function switchTo(
		to: MediaSource,
		trigger: SwitchTrigger,
		changes: Partial<Session> = {},
	) {
		if (!source || !fileId || to.file_id === source.file_id) return;
		flush();
		const from = here();
		const at = from && carryPosition(source, from, to);
		const { index } = at ?? openingIn(to).at;
		telemetry.switched(fileId, partsOf(to)[index].file_id, trigger);
		jump(to, at, { autoPlay: wantsPlay(), downgrade: null, ...changes });
	}

	function pickVersion(sourceId: string) {
		const picked = sources?.find((s) => s.file_id === sourceId);
		if (picked) switchTo(picked, "manual", { isPinned: true });
	}

	function handlePosition(
		positionSecs: number,
		durationSecs: number | null,
		force: boolean,
	) {
		if (!fileId) return;
		position.current = positionSecs;
		if (session.placement === null && placement) patch({ placement });
		reportPosition(positionSecs, durationSecs, force);
		const isLanding =
			arrivedLoad.current !== load &&
			!isSkipping.current &&
			(placement?.startSecs ?? 0) > 0;
		arrivedLoad.current = load;
		isSkipping.current = false;
		prepareNext(positionSecs, durationSecs);
		const found = skips.offer(
			positionSecs * 1000,
			durationSecs === null ? null : durationSecs * 1000,
			force || isLanding,
		);
		if (found?.isAutomatic) {
			// A skip can land a moment short of where it was sent, still inside
			// the span. Taking it again would never let the file end.
			const left = landingSecs(found, durationSecs) - positionSecs;
			if (left > SKIP_MARGIN_SECS) skip(found, durationSecs, false);
		} else if (
			found?.kind !== offer?.kind ||
			found?.endMs !== offer?.endMs ||
			offer?.load !== load
		) {
			setOffer(found && { ...found, load });
		}
	}

	/** Have the next episode ready by the time this one ends. */
	function prepareNext(positionSecs: number, durationSecs: number | null) {
		upcoming?.prepare(
			preloadStep({
				positionMs: positionSecs * 1000,
				durationMs: (durationSecs ?? 0) * 1000,
				bufferedToMs: (element ? bufferedTo(element) : 0) * 1000,
				autoplaysNext: autoplaysNext && isLastPart && !isCasting,
				isMetered: isMetered(),
				isStruggling:
					recovery.isStruggling || session.downgradedFrom.length > 0,
			}),
		);
	}

	function reportPosition(
		positionSecs: number,
		durationSecs: number | null,
		force: boolean,
	) {
		if (!fileId) return;
		report(
			{
				titleId,
				mediaId,
				fileId,
				positionSecs,
				durationSecs,
				serverPlayedAt: state?.last_played_at ?? null,
			},
			force,
		);
	}

	function handleStarted(audioTrackIndex: number | null) {
		hasStarted.current = true;
		recovery.recovered();
		setStartMs(performance.now() - askedAtMs.current);
		telemetry.started(audioTrackIndex);
		patch({
			heldSourceId: sourceId,
			// A resume point that arrives late can move the viewer to another
			// part, which must play too.
			autoPlay: true,
			failure: null,
			isOfferingNext: false,
		});
	}

	function handlePlayingChange(playing: boolean) {
		isPlaying.current = playing;
		if (playing) playsOnceLoaded(true);
		else void telemetry.flush();
	}

	/** The viewer pressed play or pause before the first picture: whatever is
	 * loaded in its place does as they last asked. In a room that is the
	 * party's to say, and its own pauses are no answer of the viewer's. */
	function playsOnceLoaded(autoPlay: boolean) {
		if (!party && !hasStarted.current) patch({ autoPlay });
	}

	function handleEnded(durationSecs: number) {
		// A multi-part source plays its parts as a playlist (issue #233): the
		// end of any part but the last moves on to the next one. Nothing is
		// reported for the part that ended -- only the last part can mark the
		// title played, and the next part's first report records the position.
		if (source && partIndex < parts.length - 1) {
			jump(source, { index: partIndex + 1, offsetMs: 0 }, { autoPlay: true });
			return;
		}
		finish(durationSecs);
		if (!next) return;
		if (autoplaysNext) onPlayNext();
		else patch({ isOfferingNext: true });
	}

	/** The title has been watched to its end. */
	function finish(durationSecs: number) {
		const end = durationSecs > 0 ? durationSecs : part?.duration_secs;
		if (end) {
			position.current = end;
			reportPosition(end, end, true);
		}
		void telemetry.flush();
	}

	function handleStall(durationMs: number, goesOn: boolean) {
		const cause = recovery.stallEnded(goesOn);
		telemetry.stalled(durationMs);
		setStalls(({ count, totalMs, causes }) => ({
			count: count + 1,
			totalMs: totalMs + durationMs,
			causes: { ...causes, [cause]: (causes[cause] ?? 0) + 1 },
		}));
		return cause === "slow_link";
	}

	async function handleSustainedStall(excuse: () => void) {
		if (!sources || !source || session.isPinned || isCasting) return;
		if (session.downgradedFrom.includes(source.file_id)) return;
		const cause = await recovery.causeOfStalls();
		if (currentLoad.current !== load) return;
		if (cause !== "slow_link") {
			excuse();
			return;
		}
		const lighter = selectDowngrade(
			sources,
			source.file_id,
			canPlay,
			qualities ?? new Map(),
			window.screen.height * window.devicePixelRatio,
		);
		const downgradedFrom = [...session.downgradedFrom, source.file_id];
		if (!lighter) {
			patch({ downgradedFrom });
			return;
		}
		switchTo(lighter, "auto", {
			downgradedFrom,
			downgrade: {
				fromSourceId: source.file_id,
				message: downgradeMessage(lighter),
			},
		});
	}

	function undoDowngrade() {
		const from = sources?.find(
			(s) => s.file_id === session.downgrade?.fromSourceId,
		);
		if (from) switchTo(from, "manual", { isPinned: true });
	}

	async function handleError(mediaErrorCode: number | undefined) {
		if (!streamUrl || !sourceId) return;
		const failure = await diagnosePlaybackFailure(streamUrl, mediaErrorCode);
		if (currentViewing.current !== viewing) return;
		// The demuxer has tried again for itself, and a television's trouble is
		// not this browser's.
		const isRecoverable =
			!isRepackaged &&
			!isCasting &&
			(hasStarted.current || recovery.isRecovering);
		if (!isRecoverable || !recovery.failed(failure.kind)) fail(failure);
	}

	function fail(failure: PlaybackFailure) {
		if (!sourceId) return;
		recovery.recovered();
		telemetry.failed(failure.kind === "network");
		void telemetry.flush();
		setSession((current) => ({
			...current,
			failure,
			failedSourceIds: [...current.failedSourceIds, sourceId],
		}));
	}

	function retry() {
		if (!source) return;
		// The retry has an element of its own, which no device is playing.
		if (isCasting) casting.stop();
		telemetry.retried();
		jump(source, here(), { autoPlay: true, attempt: session.attempt + 1 });
	}

	function startOver() {
		if (!source) return;
		discard();
		jump(source, { index: 0, offsetMs: 0 }, { autoPlay: wantsPlay() });
	}

	if (!sources) {
		// Loading renders nothing; a failed load says so and offers a retry,
		// rather than leaving an empty page.
		return sourcesError ? (
			<div className="mb-6 flex items-center gap-3">
				<p className="text-danger">{sourcesError.message}</p>
				<button
					type="button"
					onClick={() => refetchSources()}
					disabled={sourcesFetching}
					className="inline-flex items-center gap-1.5 rounded-md border border-border px-3 py-1.5 text-sm text-foreground hover:bg-accent hover:text-foreground disabled:opacity-50"
				>
					<RefreshCw
						size={14}
						className={sourcesFetching ? "animate-spin" : ""}
					/>
					Retry
				</button>
			</div>
		) : null;
	}
	if (nothingPlayable) {
		return (
			<UnplayableSources title={title} sources={sources} verdicts={verdicts} />
		);
	}
	if (!source || !part || !placement || !streamUrl) {
		return <p className="mb-6 text-muted-foreground">No streamable file.</p>;
	}

	if (isMeasuringFirst) {
		return (
			<p
				role="status"
				className="mb-6 flex aspect-video w-full max-w-4xl items-center justify-center rounded-md bg-muted text-muted-foreground"
			>
				Checking your connection…
			</p>
		);
	}

	const refused =
		isRepackaged && refusedTracks?.fileId === part.file_id
			? refusedTracks
			: NONE_REFUSED;
	const audio = isRepackaged
		? audioChoices(source, canPlay, refused.audio)
		: [];
	const audioIndex =
		audioPlayed?.fileId === part.file_id
			? audioPlayed.index
			: startAudio(audio, source.default_audio_track_index, audioPick);
	/** Asked for as the stats are read: the browser's own controls can change
	 * the track without this rendering again. */
	const readAudioIndex = () =>
		isRepackaged
			? audioIndex
			: (enabledAudioTrack(
					(element as { audioTracks?: AudioTrackListLike } | null)?.audioTracks,
				) ?? (source.audio_tracks.length === 1 ? 0 : null));
	const isDecodedHere = audio[audioIndex ?? -1]?.isDecodedHere ?? false;
	// Only a repackaged file's own streams reach the page to be drawn.
	const canDraw = isRepackaged && canDrawSubtitles();
	const imageSubtitleNames = imageSubtitles(part.subtitle_tracks, canDraw);
	const refusedSubtitleNames = refusedSubtitles(
		part.subtitle_tracks,
		refused.subtitles,
		canDraw,
	);
	const unofferedSubtitleNames = unofferedSubtitles(
		part.subtitle_tracks,
		isRepackaged,
		canDraw,
		nativeCaptions,
	);
	// The pick plays, but this browser decodes it in software: the core's
	// `Playability::Software` case, which is said rather than hidden.
	// A quality is reported only for a source with a first video track (the
	// decoding query is built from it), so `video` is present whenever
	// `choice.quality` is.
	const video = source.video_tracks[0];
	const softwareDecodeNotice =
		video && choice.quality && !decodesEfficiently(choice.quality)
			? softwareDecodeDetail(video.codec)
			: null;
	const { failure, downgrade } = session;
	const playing: Omit<PlaybackStatsInput, "audioIndex"> = {
		delivery: casting.isConnected
			? "cast"
			: isRepackaged
				? "repackaged"
				: "browser",
		source,
		partIndex,
		part,
		isAudioDecodedHere: isDecodedHere,
		stalls,
		linkBps,
		startMs,
		retries: recovery.retries,
		stopped: failure?.kind,
	};
	const copyReport = () =>
		copyStats(
			playbackStats(
				{ ...playing, audioIndex: readAudioIndex() },
				element,
				matroska?.transfer ?? null,
				window.devicePixelRatio,
			),
		);
	const anotherVersion = failure?.suggestsAnotherVersion
		? sources.find(
				(s) =>
					s.file_id !== source.file_id &&
					verdicts.get(s.file_id)?.playable === true &&
					!session.failedSourceIds.includes(s.file_id),
			)
		: undefined;

	return (
		<>
			{placement.resumedFromSecs !== null && (
				<div className="mb-4 flex items-center gap-3 rounded-md bg-muted px-4 py-2 text-sm text-foreground">
					<span>Resuming from {formatDuration(placement.resumedFromSecs)}</span>
					<button
						type="button"
						className="text-link hover:underline"
						onClick={startOver}
					>
						Start over
					</button>
				</div>
			)}

			<VideoPlayer
				key={session.attempt}
				title={title}
				src={
					castUrl ??
					((isAwaitingGrant && casting.grant?.url) ||
						`${streamUrl}${session.reloads > 0 ? `#${session.reloads}` : ""}`)
				}
				type={verdict?.playable ? verdict.mimeType : undefined}
				poster={posterUrl}
				// The subtitle files beside the part, and the tracks the server
				// named for this viewer to start on (issue #329), until they pick
				// their own in the player's menus.
				textTracks={[
					...(isRepackaged
						? embeddedTextTracks(
								part.subtitle_tracks,
								part.default_subtitle_track_index,
								part.file_id,
								refused.subtitles,
								canDraw,
							)
						: []),
					...sidecarTextTracks(
						part.subtitle_tracks,
						part.default_subtitle_track_index,
						absoluteUrl,
					),
				]}
				matroska={
					isRepackaged
						? {
								sizeBytes: part.size_bytes,
								durationSecs: part.duration_secs ?? null,
							}
						: null
				}
				audioIndex={audioIndex}
				onAudioIndexChange={(index) =>
					setAudioPlayed({ fileId: part.file_id, index })
				}
				onReadFailed={(isVisible) => recovery.readFailedBehind(isVisible)}
				onReadsGoOn={() => recovery.readsGoOnBehind()}
				onRefusedTracks={(refused) =>
					setRefusedTracks({ ...refused, fileId: part.file_id })
				}
				defaultAudioTrackIndex={source.default_audio_track_index ?? null}
				preferences={preferences}
				startKey={session.startKey}
				startTime={isAwaitingGrant ? null : placement.startSecs}
				// In a room it is the party that plays it.
				autoPlay={session.autoPlay && !party}
				onStarted={handleStarted}
				onPlayingChange={handlePlayingChange}
				onPaused={() => playsOnceLoaded(false)}
				onPosition={handlePosition}
				onEnded={handleEnded}
				onWaitStarted={(isStall) => !isCasting && recovery.waitStarted(isStall)}
				onWaitEnded={(goesOn) => recovery.waitEnded(goesOn)}
				onStall={handleStall}
				onSustainedStall={handleSustainedStall}
				onError={handleError}
				chapters={part.chapters}
				previews={previews}
				onVideo={setElement}
				onMatroskaPlayback={setMatroska}
				className="mb-4 w-full max-w-4xl"
			>
				{isStatsOpen && (
					<PlaybackStats
						playing={playing}
						readAudioIndex={readAudioIndex}
						video={element}
						matroska={matroska}
						onClose={() => setIsStatsOpen(false)}
					/>
				)}
				<div className="pointer-events-none absolute inset-x-0 top-0 z-20 flex flex-col items-center gap-2 p-4">
					{failure && (
						<Notice role="alert" message={failure.message}>
							{failure.canRetry && (
								<NoticeButton onClick={retry}>Try again</NoticeButton>
							)}
							{anotherVersion && (
								<NoticeButton
									onClick={() =>
										switchTo(anotherVersion, "manual", { autoPlay: true })
									}
								>
									Play {sourceLabel(anotherVersion)} instead
								</NoticeButton>
							)}
							{(failure.canRetry || failure.kind === "unsupported") && (
								<NoticeButton onClick={copyReport}>Copy report</NoticeButton>
							)}
						</Notice>
					)}
					{isReconnecting && !failure && (
						<Notice role="status" message="Reconnecting…" />
					)}
					{downgrade && (
						<Notice role="status" message={downgrade.message}>
							<NoticeButton onClick={undoDowngrade}>Undo</NoticeButton>
							<NoticeButton onClick={() => patch({ downgrade: null })}>
								Dismiss
							</NoticeButton>
						</Notice>
					)}
					{session.isOfferingNext && next && (
						<Notice
							role="status"
							message={`Up next: ${next.episode_number}. ${next.title}`}
						>
							<NoticeButton onClick={onPlayNext}>Play next</NoticeButton>
							<NoticeButton onClick={() => patch({ isOfferingNext: false })}>
								Dismiss
							</NoticeButton>
						</Notice>
					)}
				</div>
				{offer?.load === load && (party?.canControl ?? true) && (
					<div
						role="status"
						className="absolute right-4 bottom-24 z-20 text-sm shadow-lg"
					>
						<button
							type="button"
							onClick={() =>
								skip(
									offer,
									element?.duration || part.duration_secs || null,
									true,
								)
							}
							className="rounded-md border border-border bg-card px-4 py-2 font-medium text-foreground hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring"
						>
							{offer.reachesEnd && isLastPart && next
								? "Next episode"
								: `Skip ${offer.kind}`}
						</button>
					</div>
				)}
			</VideoPlayer>

			{softwareDecodeNotice && (
				<p className="mb-4 text-sm text-warning">{softwareDecodeNotice}</p>
			)}

			{isDecodedHere && (
				<p className="mb-4 text-sm text-muted-foreground">
					This browser can't play this film's{" "}
					{audio[audioIndex ?? -1].track.codec.toUpperCase()} sound itself, so
					Beam decodes it here. That can use more battery.
				</p>
			)}

			{imageSubtitleNames.length > 0 && (
				<p className="mb-4 text-sm text-muted-foreground">
					Subtitles stored as pictures that can't be shown here:{" "}
					{imageSubtitleNames.join(", ")}
				</p>
			)}

			{refusedSubtitleNames.length > 0 && (
				<p className="mb-4 text-sm text-muted-foreground">
					Subtitles in this file that can't be read:{" "}
					{refusedSubtitleNames.join(", ")}
				</p>
			)}

			{unofferedSubtitleNames.length > 0 && (
				<p className="mb-4 text-sm text-muted-foreground">
					Subtitles that can't be shown here:{" "}
					{unofferedSubtitleNames.join(", ")}. Another player may show them.
				</p>
			)}

			<div className="mb-6 flex flex-wrap items-center gap-3">
				{sources.length > 1 && (
					<select
						aria-label="Version"
						// The television has the version it can play.
						disabled={isCasting}
						value={source.file_id}
						onChange={(e) => pickVersion(e.target.value)}
						className="max-w-full rounded-md border border-border bg-muted px-3 py-1.5 text-sm text-foreground"
					>
						{sources.map((s) => {
							// An unplayable source is listed with its reason, not
							// hidden: it is a property of the file worth knowing.
							const verdict = verdicts.get(s.file_id);
							const unplayable = verdict && !verdict.playable ? verdict : null;
							const quality = qualities?.get(s.file_id);
							const software =
								quality !== undefined && !decodesEfficiently(quality);
							return (
								<option
									key={s.file_id}
									value={s.file_id}
									disabled={!!unplayable}
								>
									{unplayable
										? `${sourceDetails(s)} — ${unplayable.detail}`
										: joinDetails(sourceDetails(s), neededSpeed(s)) +
											(software ? " — decodes in software here" : "")}
								</option>
							);
						})}
					</select>
				)}
				{linkBps !== null && (
					<span className="text-sm text-muted-foreground">
						Your connection: {formatBitRate(linkBps)}
						{!playable.some((s) => isCarried(s, linkBps)) &&
							". No version fits it, so playback may stop to load."}
					</span>
				)}
				{playable.length > 1 && link.isSuccess && linkBps === null && (
					<Button
						variant="outline"
						size="sm"
						title="Uses up to 4 MB of data"
						onClick={() => setAllowsMeasuring(true)}
					>
						Measure connection speed (up to 4 MB)
					</Button>
				)}
				{audio.length > 1 && (
					<select
						aria-label="Audio"
						value={audioIndex ?? undefined}
						onChange={(e) => {
							setAudioPlayed(null);
							setAudioPick(audio[Number(e.target.value)].track);
						}}
						className="max-w-full rounded-md border border-border bg-muted px-3 py-1.5 text-sm text-foreground"
					>
						{audio.map((choice, index) => (
							<option
								key={choice.track.index}
								value={index}
								disabled={choice.problem !== null}
							>
								{audioLabel(choice)}
							</option>
						))}
					</select>
				)}
				{parts.length > 1 && (
					<span className="text-sm text-muted-foreground">
						Part {partIndex + 1} of {parts.length}
					</span>
				)}
				{next && (
					<span className="text-sm text-muted-foreground">
						Up next: {next.episode_number}. {next.title}
					</span>
				)}
				{isEpisode && (
					<label className="inline-flex items-center gap-2 text-sm text-foreground">
						<input
							type="checkbox"
							checked={autoplaysNext}
							onChange={(e) => {
								setAutoplaysNext(e.target.checked);
								writeAutoplayNext(e.target.checked);
							}}
						/>
						Autoplay next episode
					</label>
				)}
				{onWatchTogether && (
					<button
						type="button"
						onClick={() => {
							const at = here();
							onWatchTogether(at ? titleSecs(at.offsetMs / 1000) : 0);
						}}
						className="inline-flex items-center gap-2 rounded-md border border-border px-3 py-1.5 text-sm text-foreground hover:bg-accent hover:text-foreground"
					>
						<Users size={16} />
						Watch together
					</button>
				)}
				{!party && canCast() && castSource && (
					<button
						type="button"
						onClick={isCasting ? casting.choose : startCasting}
						disabled={isCasting && !casting.needsPress && !casting.isConnected}
						className="inline-flex items-center gap-2 rounded-md border border-border px-3 py-1.5 text-sm text-foreground hover:bg-accent hover:text-foreground disabled:opacity-50"
					>
						<Cast size={16} />
						{casting.isConnected
							? "Casting"
							: casting.needsPress
								? "Choose a device"
								: "Cast"}
					</button>
				)}
				{casting.problem && (
					<span role="status" className="text-sm text-muted-foreground">
						{casting.problem}
					</span>
				)}
				<button
					type="button"
					aria-pressed={isStatsOpen}
					onClick={() => setIsStatsOpen(!isStatsOpen)}
					className="inline-flex items-center gap-2 rounded-md border border-border px-3 py-1.5 text-sm text-foreground hover:bg-accent hover:text-foreground"
				>
					<Activity size={16} />
					Stats for nerds
				</button>
				<OpenElsewhere title={title} source={source} fileId={part.file_id} />
				<a
					href={absoluteUrl(part.download_url)}
					className="inline-flex items-center gap-2 rounded-md border border-border px-3 py-1.5 text-sm text-foreground hover:bg-accent hover:text-foreground"
				>
					<Download size={16} />
					Download
				</a>
			</div>
		</>
	);
}

/** An audio track as the menu names it, with why it is not on offer. */
function audioLabel({ track, problem }: AudioChoice): string {
	const name =
		track.title?.trim() || languageName(track.language) || "Unknown language";
	const channels = track.channel_layout ?? `${track.channels} ch`;
	const label = `${name} (${track.codec.toUpperCase()} ${channels})`;
	return problem ? `${label} — ${problem}` : label;
}

/** Something to tell the viewer over the picture, with what they can do. */
function Notice({
	role,
	message,
	children,
}: {
	role: "alert" | "status";
	message: string;
	children?: ReactNode;
}) {
	return (
		<div
			role={role}
			className="pointer-events-auto flex flex-wrap items-center gap-3 rounded-md bg-card px-4 py-2 text-sm text-foreground shadow-lg"
		>
			<span>{message}</span>
			{children}
		</div>
	);
}

function NoticeButton({
	onClick,
	children,
}: {
	onClick: () => void;
	children: ReactNode;
}) {
	return (
		<button
			type="button"
			onClick={onClick}
			className="font-medium text-link hover:underline"
		>
			{children}
		</button>
	);
}

function primarySource(sources: readonly MediaSource[]) {
	return sources.find((s) => s.is_primary) ?? sources[0];
}

/** The title is in the library, but not in a form this browser can play: each
 * source with its reason, and the primary's download, which still works. */
function UnplayableSources({
	title,
	sources,
	verdicts,
}: {
	title: string;
	sources: MediaSource[];
	verdicts: Map<string, SourceVerdict>;
}) {
	const primary = primarySource(sources);
	return (
		<section className="mb-6 max-w-4xl rounded-md border border-border bg-muted p-4">
			<h2 className="mb-2 text-lg font-semibold">
				This title can't play in this browser
			</h2>
			<ul className="mb-3 space-y-1 text-sm text-foreground">
				{sources.map((s) => {
					const verdict = verdicts.get(s.file_id);
					return (
						<li key={s.file_id}>
							<span className="font-medium">{sourceDetails(s)}</span>
							{verdict && !verdict.playable && `: ${verdict.detail}`}
						</li>
					);
				})}
			</ul>
			{primary && (
				<div className="flex flex-wrap items-center gap-3">
					<OpenElsewhere
						title={title}
						source={primary}
						fileId={primary.file_id}
					/>
					<a
						href={absoluteUrl(primary.download_url)}
						className="inline-flex items-center gap-2 rounded-md border border-border px-3 py-1.5 text-sm text-foreground hover:bg-accent hover:text-foreground"
					>
						<Download size={16} />
						Download to play it in a desktop player
					</a>
				</div>
			)}
		</section>
	);
}

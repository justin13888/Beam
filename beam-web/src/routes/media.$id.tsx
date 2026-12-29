import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute, Link } from "@tanstack/react-router";
import { RefreshCw, Star } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { Credits } from "@/components/Credits";
import { EpisodeList } from "@/components/EpisodeList";
import { ListLoading } from "@/components/ListStatus";
import { NotFoundPage } from "@/components/NotFoundPage";
import { ReportIssue } from "@/components/ReportIssue";
import { RouteError } from "@/components/RouteError";
import {
	mediaQueryOptions,
	sourcesQueryOptions,
	TitlePlayer,
} from "@/components/TitlePlayer";
import { Button } from "@/components/ui/button";
import { WatchedButton } from "@/components/WatchedButton";
import { useAuth } from "@/hooks/auth";
import { usePageTitle } from "@/hooks/usePageTitle";
import { createWatchRoom, keepPlace } from "@/hooks/useWatchTogether";
import { apiClient } from "@/lib/apiClient";
import { artworkSrc } from "@/lib/artwork";
import {
	countOf,
	displayTitle,
	formatRuntime,
	posterPath,
} from "@/lib/mediaLabels";
import { apiError } from "@/lib/problem";
import { onProgressAccepted, withTitleState } from "@/lib/progressReporter";
import { requireSignIn } from "@/lib/routeGuards";
import { linkedEpisode, nextPlayableEpisode } from "@/lib/upNext";
import { watchedOf } from "@/lib/watched";

type EpisodeMetadata = components["schemas"]["EpisodeMetadata"];

/** What a link to a title may name: the file to play and, for a show, the
 * episode it belongs to. */
interface MediaSearch {
	fileId?: string;
	episodeId?: string;
}

export const Route = createFileRoute("/media/$id")({
	validateSearch: (search: Record<string, unknown>): MediaSearch => ({
		fileId: typeof search.fileId === "string" ? search.fileId : undefined,
		episodeId:
			typeof search.episodeId === "string" ? search.episodeId : undefined,
	}),
	beforeLoad: requireSignIn,
	loader: async ({ context: { queryClient }, params: { id } }) => {
		// A cached document shows at once, but the viewer may have played the
		// title since it was fetched, here or on another device, so it is asked
		// for again.
		return queryClient.ensureQueryData({
			...mediaQueryOptions(id),
			revalidateIfStale: true,
		});
	},
	// The app's own error surface, same as every other route -- TanStack's
	// `ErrorComponent` renders a bare stack trace and offers no way back.
	errorComponent: RouteError,
	pendingComponent: ListLoading,
	component: RouteComponent,
});

function RouteComponent() {
	const { id } = Route.useParams();
	return <MediaDetailPage key={id} mediaId={id} />;
}

/** The episode being played, and how it came to be. */
interface Selection {
	episodeId: string | null;
	/** The file a link named; another episode's is not the viewer's pick. */
	fileId: string | null;
	/** Whether it was opened to play at once. */
	autoPlay: boolean;
	/** Counts the links followed here, each of which opens the player afresh. */
	visit: number;
}

function MediaDetailPage({ mediaId }: { mediaId: string }) {
	const link = Route.useSearch();
	const navigate = Route.useNavigate();
	const { user } = useAuth();
	const queryClient = useQueryClient();
	const {
		data: metadata,
		isFetching,
		refetch,
	} = useQuery({
		...mediaQueryOptions(mediaId),
		// The loader has just asked.
		refetchOnMount: false,
	});
	const movie = metadata?.media_type === "movie" ? metadata : null;
	const show = metadata?.media_type === "show" ? metadata : null;

	// The server answers each reported position with the title's new state,
	// which keeps the document current without asking for it again.
	useEffect(
		() =>
			onProgressAccepted((sample, state) => {
				queryClient.setQueryData(
					mediaQueryOptions(sample.mediaId).queryKey,
					(media) => media && withTitleState(media, sample.titleId, state),
				);
			}),
		[queryClient],
	);

	// Admin-only: force this title's enrichment (poster/genres/ratings) to be
	// re-fetched on the next worker sweep -- surfaces
	// `POST /v1/admin/media/{id}/refresh` (E3) in the UI.
	const refreshMetadataMutation = useMutation({
		mutationFn: async () => {
			const { error, response } = await apiClient.POST(
				"/v1/admin/media/{id}/refresh",
				{
					params: { path: { id: mediaId } },
					credentials: "include",
				},
			);
			if (error || !response.ok) {
				throw apiError(error, "Failed to request a metadata refresh");
			}
		},
		onSuccess: () => {
			toast.success(
				"Metadata refresh queued -- it will be re-fetched on the next enrichment sweep",
			);
		},
		onError: (error) => {
			// The thrown ApiError already carries the server's explanation and
			// its fallback; re-stating a fixed string here discarded it.
			toast.error(error.message);
		},
	});

	// A season marks each of its episodes and a show each of its seasons, so the
	// title is read back rather than patched, as are the lists it is on.
	const watchedMutation = useMutation({
		mutationFn: async ({ id, watched }: { id: string; watched: boolean }) => {
			const request = {
				params: { path: { id } },
				credentials: "include",
			} as const;
			const { error, response } = watched
				? await apiClient.PUT("/v1/media/{id}/watched", request)
				: await apiClient.DELETE("/v1/media/{id}/watched", request);
			if (error || !response.ok) {
				throw apiError(
					error,
					`It could not be marked ${watched ? "watched" : "unwatched"}`,
				);
			}
		},
		onSuccess: () =>
			Promise.all([
				queryClient.invalidateQueries({
					queryKey: mediaQueryOptions(mediaId).queryKey,
					exact: true,
				}),
				...["continue-watching", "history"].map((list) =>
					queryClient.invalidateQueries({
						queryKey: [list],
						refetchType: "all",
					}),
				),
			]),
		onError: (error) => {
			toast.error(error.message);
		},
	});
	const togetherMutation = useMutation({
		mutationFn: ({ id, atSecs }: { id: string; atSecs: number }) =>
			createWatchRoom(id, atSecs),
		onSuccess: (joined) => {
			keepPlace(joined);
			return navigate({ to: "/watch/$id", params: { id: joined.room.id } });
		},
		onError: (error) => {
			toast.error(error.message);
		},
	});
	const setWatched = (id: string, watched: boolean) =>
		watchedMutation.mutate({ id, watched });

	// What the address names, until another episode is picked or advanced to.
	// The address follows, so that a reload, or signing in again, comes back to
	// the episode on screen rather than the one first opened.
	const opened = (visit: number): Selection => ({
		episodeId: show ? (linkedEpisode(show.seasons, link)?.id ?? null) : null,
		fileId: link.fileId ?? null,
		autoPlay: false,
		visit,
	});
	const [selection, setSelection] = useState(() => opened(0));
	const [followed, setFollowed] = useState(link);
	if (
		followed.episodeId !== link.episodeId ||
		followed.fileId !== link.fileId
	) {
		setFollowed(link);
		const isOurs =
			link.fileId === undefined && link.episodeId === selection.episodeId;
		if (!isOurs) setSelection(opened(selection.visit + 1));
	}
	/** Counts selections, so one made meanwhile overrides a pending advance. */
	const selections = useRef(0);

	usePageTitle(metadata ? displayTitle(metadata.title) : "Media not found");
	if (!metadata) {
		return (
			<NotFoundPage heading="Media not found">
				It is not in a library you can watch, or has been removed.
			</NotFoundPage>
		);
	}

	const episode =
		show?.seasons
			.flatMap((season) => season.episodes)
			.find((e) => e.id === selection.episodeId) ?? null;
	const next = show ? nextPlayableEpisode(show.seasons, episode?.id) : null;

	function select(episode: EpisodeMetadata, autoPlay: boolean) {
		selections.current += 1;
		setSelection({
			episodeId: episode.id,
			fileId: null,
			autoPlay,
			visit: selection.visit,
		});
		void navigate({
			search: { episodeId: episode.id },
			replace: true,
			resetScroll: false,
		});
		// The page may have been open for hours, and the episode played
		// elsewhere since.
		void refetch();
	}

	async function playNext(episode: EpisodeMetadata) {
		const selected = selections.current;
		// Fetched before moving on, so the player goes from one episode to the
		// next without leaving the page, and with it fullscreen. A failure is
		// the player's to show.
		await queryClient
			.fetchQuery(sourcesQueryOptions(episode.id))
			.catch(() => undefined);
		if (selections.current === selected) select(episode, true);
	}

	const title = displayTitle(metadata.title);
	const { original } = metadata.title;
	const poster = artworkSrc(posterPath(metadata));
	const backdrop = artworkSrc(metadata.backdrop_url);
	const rating = metadata.ratings?.tmdb;
	const watched = show
		? watchedOf(show.seasons.flatMap((season) => season.episodes))
		: {
				isWatched: movie?.user_state.played ?? false,
				count: 0,
				total: 0,
			};
	const facts = [
		metadata.year?.toString(),
		movie &&
			formatRuntime(movie.runtime_mins ?? (movie.duration_secs ?? 0) / 60),
		show && countOf(show.season_count, "season"),
		show && countOf(show.episode_count, "episode"),
		metadata.content_rating,
		watched.isWatched
			? "Watched"
			: watched.count > 0 && `${watched.count} of ${watched.total} watched`,
	].filter(Boolean);

	return (
		<div className="container mx-auto p-4">
			{backdrop && (
				<img
					src={backdrop}
					alt=""
					className="mb-4 h-40 w-full rounded-md object-cover sm:h-64 lg:h-80"
				/>
			)}
			<div className="mb-6 flex flex-col gap-4 sm:flex-row sm:gap-6">
				{poster && (
					<img
						src={poster}
						alt={title}
						className="w-32 self-start rounded-md object-cover sm:w-48"
					/>
				)}
				<div className="min-w-0 flex-1">
					<h1 className="text-3xl font-bold break-words">{title}</h1>
					{original !== title && (
						<p className="mt-1 text-muted-foreground">{original}</p>
					)}
					<ul
						aria-label="Details"
						className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 text-sm text-muted-foreground"
					>
						{facts.map((fact) => (
							<li key={String(fact)}>{fact}</li>
						))}
						{rating != null && rating > 0 && (
							<li className="inline-flex items-center gap-1">
								<Star size={14} className="text-warning" aria-hidden />
								<span className="sr-only">Rated</span>
								{rating.toFixed(1)}
								<span className="sr-only">out of 10</span>
							</li>
						)}
					</ul>
					{metadata.genres.length > 0 && (
						<ul aria-label="Genres" className="mt-3 flex flex-wrap gap-2">
							{metadata.genres.map((genre) => (
								<li
									key={genre}
									className="rounded-full border border-border bg-muted px-2.5 py-0.5 text-xs"
								>
									{genre}
								</li>
							))}
						</ul>
					)}
					{movie?.collection && (
						<p className="mt-3 text-sm">
							Part of{" "}
							<Link
								to="/collections/$id"
								params={{ id: movie.collection.id }}
								className="font-medium text-link hover:underline"
							>
								{movie.collection.name}
							</Link>
						</p>
					)}
					{metadata.description && (
						<p className="mt-4 max-w-prose">{metadata.description}</p>
					)}
					<div className="mt-4 flex flex-wrap gap-2">
						<WatchedButton
							isWatched={watched.isWatched}
							subject={show ? "show" : undefined}
							disabled={
								watchedMutation.isPending ||
								(show !== null && watched.total === 0)
							}
							onToggle={(next) => setWatched(metadata.id, next)}
						/>
						{user && !user.is_admin && <ReportIssue mediaId={metadata.id} />}
						{user?.is_admin && (
							<Button
								variant="outline"
								size="sm"
								onClick={() => refreshMetadataMutation.mutate()}
								disabled={refreshMetadataMutation.isPending}
								title="Re-fetch this title's metadata (poster, genres, ratings) on the next enrichment sweep"
							>
								<RefreshCw
									className={
										refreshMetadataMutation.isPending ? "animate-spin" : ""
									}
									aria-hidden
								/>
								{refreshMetadataMutation.isSuccess
									? "Refresh queued"
									: "Refresh metadata"}
							</Button>
						)}
						{user?.is_admin && (
							<Button
								asChild
								variant="ghost"
								size="sm"
								className="text-muted-foreground"
							>
								<Link
									to="/admin"
									search={{ tab: "metadata", media: metadata.id }}
								>
									Fix match
								</Link>
							</Button>
						)}
					</div>
				</div>
			</div>

			{movie || episode ? (
				<TitlePlayer
					key={selection.visit}
					titleId={episode?.id ?? metadata.id}
					mediaId={metadata.id}
					title={title}
					posterUrl={poster ?? null}
					state={(episode ?? movie)?.user_state ?? null}
					isStateSettled={!isFetching}
					requestedFileId={selection.fileId}
					autoPlay={selection.autoPlay}
					isEpisode={episode !== null}
					next={next}
					onPlayNext={() => next && void playNext(next)}
					onWatchTogether={(atSecs) => {
						// A second press would make a second room.
						if (togetherMutation.isPending) return;
						togetherMutation.mutate({ id: episode?.id ?? metadata.id, atSecs });
					}}
				/>
			) : (
				<p className="mb-6 text-muted-foreground">Select an episode to play.</p>
			)}

			{show && (
				<EpisodeList
					seasons={show.seasons}
					activeEpisodeId={episode?.id ?? null}
					onSelect={(picked) => select(picked, false)}
					onSetWatched={setWatched}
					isMarking={watchedMutation.isPending}
				/>
			)}

			<Credits cast={metadata.cast ?? []} crew={metadata.crew ?? []} />
		</div>
	);
}

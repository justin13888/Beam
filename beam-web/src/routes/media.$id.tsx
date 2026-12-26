import {
	queryOptions,
	useMutation,
	useQuery,
	useQueryClient,
} from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { RefreshCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { RouteError } from "@/components/RouteError";
import { sourcesQueryOptions, TitlePlayer } from "@/components/TitlePlayer";
import { useAuth } from "@/hooks/auth";
import { apiClient } from "@/lib/apiClient";
import { artworkSrc } from "@/lib/artwork";
import { apiError } from "@/lib/problem";
import { onProgressAccepted, withTitleState } from "@/lib/progressReporter";
import { linkedEpisode, nextPlayableEpisode } from "@/lib/upNext";

type MediaMetadata = components["schemas"]["MediaMetadata"];
type ShowMetadata = components["schemas"]["ShowMetadata"];
type EpisodeMetadata = components["schemas"]["EpisodeMetadata"];

const mediaQueryOptions = (mediaId: string) =>
	queryOptions({
		queryKey: ["media", mediaId],
		queryFn: async (): Promise<MediaMetadata | null> => {
			const { data, error, response } = await apiClient.GET("/v1/media/{id}", {
				params: { path: { id: mediaId } },
				credentials: "include",
			});
			if (response.status === 404) return null;
			if (error) throw apiError(error, "Failed to load media metadata");
			return data ?? null;
		},
	});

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
	component: RouteComponent,
});

function RouteComponent() {
	const { id } = Route.useParams();
	const { fileId, episodeId } = Route.useSearch();
	// A link to another title, file or episode opens the page afresh.
	return (
		<MediaDetailPage
			key={`${id}/${episodeId}/${fileId}`}
			mediaId={id}
			fileId={fileId}
			episodeId={episodeId}
		/>
	);
}

function MediaDetailPage({
	mediaId,
	fileId,
	episodeId,
}: MediaSearch & { mediaId: string }) {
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

	// The episode being played, and whether it was opened to play at once: the
	// one the link names, until another is picked or advanced to.
	const [selection, setSelection] = useState<{
		episodeId: string | null;
		/** The file the link named; another episode's is not the viewer's pick. */
		fileId: string | null;
		autoPlay: boolean;
	}>(() => ({
		episodeId: show
			? (linkedEpisode(show.seasons, { episodeId, fileId })?.id ?? null)
			: null,
		fileId: fileId ?? null,
		autoPlay: false,
	}));
	/** Counts selections, so one made meanwhile overrides a pending advance. */
	const selections = useRef(0);

	const media = movie ?? show;
	if (!media) {
		return (
			<div className="container mx-auto p-4">
				<p>Media not found.</p>
			</div>
		);
	}

	const episode =
		show?.seasons
			.flatMap((season) => season.episodes)
			.find((e) => e.id === selection.episodeId) ?? null;
	const next = show ? nextPlayableEpisode(show.seasons, episode?.id) : null;

	function select(episode: EpisodeMetadata, autoPlay: boolean) {
		selections.current += 1;
		setSelection({ episodeId: episode.id, fileId: null, autoPlay });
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

	const title = media.title.original;
	const year = media.year;
	const description = media.description ?? null;
	const posterUrl = artworkSrc(
		movie ? movie.poster_url : (show?.seasons[0]?.poster_url ?? null),
	);

	return (
		<div className="container mx-auto p-4">
			<div className="mb-6 flex gap-6">
				{posterUrl && (
					<img
						src={posterUrl}
						alt={title}
						className="w-48 rounded-md object-cover"
					/>
				)}
				<div className="flex-1">
					<div className="flex items-start justify-between gap-4">
						<h1 className="text-3xl font-bold">{title}</h1>
						{user?.is_admin && (
							<button
								type="button"
								onClick={() => refreshMetadataMutation.mutate()}
								disabled={refreshMetadataMutation.isPending}
								title="Re-fetch this title's metadata (poster, genres, ratings) on the next enrichment sweep"
								className="inline-flex shrink-0 items-center gap-1.5 rounded-md border border-gray-700 px-2.5 py-1 text-xs text-gray-400 hover:bg-gray-800 hover:text-white disabled:opacity-50"
							>
								<RefreshCw
									size={12}
									className={
										refreshMetadataMutation.isPending ? "animate-spin" : ""
									}
								/>
								{refreshMetadataMutation.isSuccess
									? "Refresh queued"
									: "Refresh metadata"}
							</button>
						)}
					</div>
					{year && <p className="mt-1 text-gray-400">{year}</p>}
					{description && <p className="mt-4">{description}</p>}
				</div>
			</div>

			{movie || episode ? (
				<TitlePlayer
					titleId={episode?.id ?? media.id}
					mediaId={media.id}
					title={title}
					posterUrl={posterUrl ?? null}
					state={(episode ?? movie)?.user_state ?? null}
					isStateSettled={!isFetching}
					requestedFileId={selection.fileId}
					autoPlay={selection.autoPlay}
					isEpisode={episode !== null}
					next={next}
					onPlayNext={() => next && void playNext(next)}
				/>
			) : (
				<p className="mb-6 text-gray-500">Select an episode to play.</p>
			)}

			{show && (
				<EpisodeList
					show={show}
					activeEpisodeId={episode?.id ?? null}
					onSelect={(picked) => select(picked, false)}
				/>
			)}
		</div>
	);
}

/** Exported for component tests (see `media.$id.test.tsx`); rendered only by
 * this route. */
export function EpisodeList({
	show,
	activeEpisodeId,
	onSelect,
}: {
	show: ShowMetadata;
	activeEpisodeId: string | null;
	onSelect: (episode: EpisodeMetadata) => void;
}) {
	return (
		<div className="space-y-6">
			{show.seasons.map((season) => (
				<section key={season.season_number}>
					<h2 className="mb-3 text-xl font-semibold">
						Season {season.season_number}
					</h2>
					<ul className="divide-y divide-gray-700">
						{season.episodes.map((episode) => {
							const isActive = episode.id === activeEpisodeId;
							return (
								<li key={episode.id}>
									<button
										type="button"
										disabled={!episode.file_id}
										aria-current={isActive || undefined}
										onClick={() => onSelect(episode)}
										className={`w-full px-2 py-3 text-left hover:bg-gray-800 disabled:opacity-50 ${isActive ? "bg-gray-800" : ""}`}
									>
										<span className="mr-2 text-gray-400">
											{episode.episode_number}.
										</span>
										<span>{episode.title}</span>
										{!episode.file_id && (
											<span className="ml-2 text-xs text-gray-500">
												No file
											</span>
										)}
										{episode.description && (
											<p className="mt-1 text-sm text-gray-500">
												{episode.description}
											</p>
										)}
									</button>
								</li>
							);
						})}
					</ul>
				</section>
			))}
		</div>
	);
}

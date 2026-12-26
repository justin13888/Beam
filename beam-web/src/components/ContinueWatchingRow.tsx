import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { Play } from "lucide-react";
import type { components } from "@/api.gen";
import { LoadError } from "@/components/ListStatus";
import { apiClient } from "@/lib/apiClient";
import { artworkSrc } from "@/lib/artwork";
import { episodeCode, formatRemaining, joinDetails } from "@/lib/mediaLabels";
import { apiError } from "@/lib/problem";

type ContinueWatchingItem = components["schemas"]["ContinueWatchingItem"];

export const continueWatchingQuery = {
	queryKey: ["continue-watching"],
	queryFn: async (): Promise<ContinueWatchingItem[]> => {
		const { data, error } = await apiClient.GET("/v1/continue-watching", {
			params: { query: { first: 20 } },
			credentials: "include",
		});
		if (error) throw apiError(error, "Failed to load continue watching");
		return data.items;
	},
};

/** Horizontal row of what to carry on with (FR-509): films and episodes under
 * way, and the next episode of a show whose last one was finished. Each links
 * straight to the file to play, so a mid-season episode resumes without having
 * to be picked from the list again. */
export function ContinueWatchingRow() {
	const { data: items, error, refetch } = useQuery(continueWatchingQuery);

	if (!error && !items?.length) return null;
	return (
		<section aria-labelledby="continue-watching" className="mb-10">
			<h2 id="continue-watching" className="mb-4 text-xl font-semibold">
				Continue Watching
			</h2>
			{error && <LoadError message={error.message} onRetry={() => refetch()} />}
			<ul className="flex gap-4 overflow-x-auto pb-2">
				{items?.map((item) => (
					<li key={item.file_id} className="w-56 shrink-0">
						<ContinueWatchingCard item={item} />
					</li>
				))}
			</ul>
		</section>
	);
}

function ContinueWatchingCard({ item }: { item: ContinueWatchingItem }) {
	const isNextUp = item.reason === "next_up";
	const progress = item.duration_secs
		? Math.min(1, item.position_secs / item.duration_secs)
		: 0;
	// A landscape still, which says "carry on from here" for an episode
	// better than its show's cover does.
	const art = artworkSrc(
		item.thumbnail_url ?? item.backdrop_url ?? item.poster_url,
	);
	return (
		<Link
			to="/media/$id"
			params={{ id: item.media_id }}
			search={{
				fileId: item.file_id,
				episodeId: item.episode_id ?? undefined,
			}}
			className="group block rounded-md"
		>
			<div className="relative aspect-video w-full overflow-hidden rounded-md bg-muted">
				{art && (
					<img
						src={art}
						alt=""
						className="h-full w-full object-cover transition-transform group-hover:scale-105"
					/>
				)}
				<div className="absolute inset-0 flex items-center justify-center">
					<span
						className={`rounded-full bg-card p-2 transition-opacity ${art ? "opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100" : ""}`}
					>
						<Play size={24} aria-hidden />
					</span>
				</div>
				{progress > 0 && (
					<div className="absolute inset-x-0 bottom-0 h-1 bg-accent">
						<div
							className="h-full bg-link"
							style={{ width: `${progress * 100}%` }}
						/>
					</div>
				)}
			</div>
			<h3 className="mt-2 line-clamp-1 text-sm font-medium">{item.title}</h3>
			{item.media_type === "show" && (
				<p className="line-clamp-1 text-xs">
					{joinDetails(
						episodeCode(item.season_number, item.episode_number),
						item.episode_title,
					)}
				</p>
			)}
			<p className="text-xs text-muted-foreground">
				{isNextUp
					? "Next episode"
					: formatRemaining(item.position_secs, item.duration_secs)}
			</p>
		</Link>
	);
}

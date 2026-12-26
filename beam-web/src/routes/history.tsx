import { useInfiniteQuery } from "@tanstack/react-query";
import { createFileRoute, Link, useNavigate } from "@tanstack/react-router";
import { CheckCircle2, Play, RotateCcw } from "lucide-react";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { ListLoading, LoadError, LoadMore } from "@/components/ListStatus";
import { Button } from "@/components/ui/button";
import { usePageTitle } from "@/hooks/usePageTitle";
import { apiClient } from "@/lib/apiClient";
import { artworkSrc } from "@/lib/artwork";
import { episodeCode, joinDetails } from "@/lib/mediaLabels";
import { apiError } from "@/lib/problem";
import { requireSignIn } from "@/lib/routeGuards";
import { RouteError } from "../components/RouteError";

type HistoryItem = components["schemas"]["HistoryItem"];

/** Matches the server's default page size for `GET /v1/history`. */
const PAGE_SIZE = 50;

export const Route = createFileRoute("/history")({
	beforeLoad: requireSignIn,
	errorComponent: RouteError,
	component: HistoryPage,
});

/** Short relative label for an RFC3339 timestamp (falls back to a date). */
function formatRelative(iso: string): string {
	const then = new Date(iso).getTime();
	if (Number.isNaN(then)) return iso;
	const diffSecs = Math.floor((Date.now() - then) / 1000);
	if (diffSecs < 60) return "Just now";
	const diffMins = Math.floor(diffSecs / 60);
	if (diffMins < 60) return `${diffMins}m ago`;
	const diffHrs = Math.floor(diffMins / 60);
	if (diffHrs < 24) return `${diffHrs}h ago`;
	const diffDays = Math.floor(diffHrs / 24);
	if (diffDays < 30) return `${diffDays}d ago`;
	return new Date(then).toLocaleDateString();
}

export function HistoryPage() {
	usePageTitle("Watch History");
	const query = useInfiniteQuery({
		queryKey: ["history"],
		queryFn: async ({ pageParam }) => {
			const { data, error } = await apiClient.GET("/v1/history", {
				params: { query: { first: PAGE_SIZE, after: pageParam } },
				credentials: "include",
			});
			if (error || data === undefined) {
				throw apiError(error, "Failed to load watch history");
			}
			return data;
		},
		initialPageParam: undefined as string | undefined,
		getNextPageParam: (lastPage) =>
			lastPage.page_info.has_next_page
				? (lastPage.page_info.end_cursor ?? undefined)
				: undefined,
	});
	const { error } = query;
	const items = query.data?.pages.flatMap((page) => page.items);

	return (
		<div className="container mx-auto max-w-3xl p-4">
			<h1 className="mb-6 text-2xl font-bold">Watch History</h1>

			{error && !query.isFetchNextPageError && (
				<LoadError message={error.message} onRetry={() => query.refetch()} />
			)}
			{query.isLoading && <ListLoading />}
			{items?.length === 0 && (
				<p className="py-8 text-muted-foreground">
					Nothing watched yet. Anything you play shows up here.
				</p>
			)}
			{items && items.length > 0 && (
				<>
					<ul className="space-y-3">
						{items.map((item) => (
							<HistoryRow key={item.episode_id ?? item.media_id} item={item} />
						))}
					</ul>
					<LoadMore query={query} />
				</>
			)}
		</div>
	);
}

function HistoryRow({ item }: { item: HistoryItem }) {
	const navigate = useNavigate();
	const poster = artworkSrc(item.poster_url);
	const progress = item.duration_secs
		? Math.min(1, item.position_secs / item.duration_secs)
		: 0;
	const page = {
		to: "/media/$id",
		params: { id: item.media_id },
		search: {
			fileId: item.file_id,
			episodeId: item.episode_id ?? undefined,
		},
	} as const;

	/** Restart from the beginning: zero the resume point (keeping the known
	 * duration so the row's percentage stays meaningful), then open the same
	 * deep link Resume uses. */
	const handleStartOver = async () => {
		const { error, response } = await apiClient.PUT(
			"/v1/files/{file_id}/progress",
			{
				params: { path: { file_id: item.file_id } },
				body: { position_secs: 0, duration_secs: item.duration_secs },
				credentials: "include",
			},
		);
		if (error || !response.ok) {
			toast.error(apiError(error, "Failed to reset progress").message);
			return;
		}
		navigate(page);
	};

	return (
		<li className="flex flex-wrap items-center gap-4 rounded-lg border border-border bg-card p-3">
			<div className="aspect-2/3 w-14 shrink-0 overflow-hidden rounded bg-muted">
				{poster && (
					<img
						src={poster}
						alt=""
						loading="lazy"
						className="h-full w-full object-cover"
					/>
				)}
			</div>

			<div className="min-w-40 flex-1">
				<h2 className="line-clamp-2 text-sm font-medium">{item.title}</h2>
				{item.media_type === "show" && (
					<p className="line-clamp-2 text-xs">
						{joinDetails(
							episodeCode(item.season_number, item.episode_number),
							item.episode_title,
						)}
					</p>
				)}
				<p className="mt-0.5 text-xs text-muted-foreground">
					Watched {formatRelative(item.last_played_at)}
				</p>
				{item.played ? (
					<span className="mt-1.5 inline-flex items-center gap-1 text-xs font-medium text-success">
						<CheckCircle2 size={12} aria-hidden />
						Completed
					</span>
				) : (
					<div className="mt-2 h-1 w-full max-w-48 rounded bg-accent">
						<div
							className="h-full rounded bg-link"
							style={{ width: `${progress * 100}%` }}
						/>
					</div>
				)}
			</div>

			<div className="flex shrink-0 items-center gap-2">
				<Button asChild size="sm">
					<Link {...page}>
						<Play size={12} aria-hidden />
						Resume
					</Link>
				</Button>
				<Button variant="outline" size="sm" onClick={handleStartOver}>
					<RotateCcw size={12} aria-hidden />
					Start over
				</Button>
			</div>
		</li>
	);
}

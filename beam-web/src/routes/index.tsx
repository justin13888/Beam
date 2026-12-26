import { useQuery } from "@tanstack/react-query";
import { createFileRoute, Link } from "@tanstack/react-router";
import { ChevronRight } from "lucide-react";
import { useId } from "react";
import type { components } from "@/api.gen";
import {
	ContinueWatchingRow,
	continueWatchingQuery,
} from "@/components/ContinueWatchingRow";
import { ListLoading, LoadError } from "@/components/ListStatus";
import { TitleCard } from "@/components/TitleCard";
import { useAuth } from "@/hooks/auth";
import { usePageTitle } from "@/hooks/usePageTitle";
import { apiClient } from "@/lib/apiClient";
import { countOf, joinDetails } from "@/lib/mediaLabels";
import { apiError } from "@/lib/problem";
import { requireSignIn } from "@/lib/routeGuards";
import { RouteError } from "../components/RouteError";

type MediaMetadata = components["schemas"]["MediaMetadata"];

export const Route = createFileRoute("/")({
	beforeLoad: requireSignIn,
	errorComponent: RouteError,
	component: HomePage,
});

/** One of the home page's rows of titles: the first of them, by one sort. */
const titleRowQuery = (
	sortBy: "date_added" | "rating",
	/** Only titles rated at least this. */
	minRating?: number,
) => ({
	queryKey: ["media", "row", sortBy],
	queryFn: async (): Promise<MediaMetadata[]> => {
		const { data, error } = await apiClient.GET("/v1/media", {
			params: {
				query: {
					first: 20,
					sort_by: sortBy,
					sort_order: "desc",
					min_rating: minRating,
				},
			},
			credentials: "include",
		});
		if (error) throw apiError(error, "Failed to load titles");
		return data.items;
	},
});

const recentlyAddedQuery = titleRowQuery("date_added");
// An unrated title counts as 0, and would fill out a short row with titles
// nobody has rated.
const topRatedQuery = titleRowQuery("rating", 0.1);

const librariesQuery = {
	queryKey: ["libraries"],
	queryFn: async () => {
		const { data, error } = await apiClient.GET("/v1/libraries", {
			credentials: "include",
		});
		if (error) throw apiError(error, "Failed to load libraries");
		return data.items;
	},
};

function HomePage() {
	usePageTitle("Home");
	const { user } = useAuth();
	const isAdmin = user?.is_admin ?? false;
	const continueWatching = useQuery(continueWatchingQuery);
	const recentlyAdded = useQuery(recentlyAddedQuery);
	const topRated = useQuery(topRatedQuery);
	const rows = [continueWatching, recentlyAdded, topRated];

	return (
		<div className="container mx-auto p-4">
			<h1 className="sr-only">Home</h1>
			{rows.some((row) => row.isLoading) && <ListLoading />}
			{rows.every((row) => row.data?.length === 0) && (
				<div className="py-12 text-center">
					<h2 className="text-xl font-semibold">Nothing here yet</h2>
					<p className="mt-2 text-muted-foreground">
						{isAdmin
							? "Create a library and scan it, and what you can watch appears here."
							: "What you can watch appears here once a library has titles."}
					</p>
				</div>
			)}
			<ContinueWatchingRow />
			<TitleRow heading="Recently added" query={recentlyAdded} />
			<TitleRow heading="Top rated" query={topRated} />
			<Libraries isAdmin={isAdmin} />
		</div>
	);
}

function TitleRow({
	heading,
	query: { data: titles, error, refetch },
}: {
	heading: string;
	query: {
		data?: MediaMetadata[];
		error: Error | null;
		refetch: () => unknown;
	};
}) {
	const id = useId();
	if (!error && !titles?.length) return null;
	return (
		<section aria-labelledby={id} className="mb-10">
			<h2 id={id} className="mb-4 text-xl font-semibold">
				{heading}
			</h2>
			{error && <LoadError message={error.message} onRetry={() => refetch()} />}
			<ul className="flex gap-4 overflow-x-auto pb-2">
				{titles?.map((media) => (
					<li key={media.id} className="w-36 shrink-0">
						<TitleCard media={media} />
					</li>
				))}
			</ul>
		</section>
	);
}

function Libraries({ isAdmin }: { isAdmin: boolean }) {
	const { data: libraries, error, refetch } = useQuery(librariesQuery);
	return (
		<section aria-labelledby="your-libraries">
			<div className="mb-4 flex flex-wrap items-center justify-between gap-2">
				<h2 id="your-libraries" className="text-xl font-semibold">
					Your Libraries
				</h2>
				<Link
					to="/libraries"
					className="inline-flex items-center gap-1 text-sm text-link hover:underline"
				>
					{isAdmin ? "Manage Libraries" : "Browse Libraries"}
					<ChevronRight size={14} aria-hidden />
				</Link>
			</div>
			{error && <LoadError message={error.message} onRetry={() => refetch()} />}
			<ul className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">
				{libraries?.slice(0, 6).map((library) => (
					<li key={library.id}>
						<Link
							to="/libraries/$id"
							params={{ id: library.id }}
							className="block rounded-xl border border-border bg-card p-4 transition-colors hover:bg-accent"
						>
							<h3 className="truncate font-medium">{library.name}</h3>
							<p className="mt-1 text-xs text-muted-foreground">
								{joinDetails(
									countOf(library.file_count, "file"),
									library.description,
								)}
							</p>
						</Link>
					</li>
				))}
			</ul>
		</section>
	);
}

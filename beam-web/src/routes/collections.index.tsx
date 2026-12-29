import { useInfiniteQuery } from "@tanstack/react-query";
import { createFileRoute, Link } from "@tanstack/react-router";
import { ListLoading, LoadError, LoadMore } from "@/components/ListStatus";
import { RouteError } from "@/components/RouteError";
import { Poster } from "@/components/TitleCard";
import { usePageTitle } from "@/hooks/usePageTitle";
import { apiClient } from "@/lib/apiClient";
import { countOf } from "@/lib/mediaLabels";
import { apiError } from "@/lib/problem";
import { requireSignIn } from "@/lib/routeGuards";

const PAGE_SIZE = 48;

export const Route = createFileRoute("/collections/")({
	beforeLoad: requireSignIn,
	errorComponent: RouteError,
	component: CollectionsPage,
});

function CollectionsPage() {
	usePageTitle("Collections");
	const query = useInfiniteQuery({
		queryKey: ["collections"],
		queryFn: async ({ pageParam }) => {
			const { data, error } = await apiClient.GET("/v1/collections", {
				params: { query: { first: PAGE_SIZE, after: pageParam } },
				credentials: "include",
			});
			if (error || data === undefined) {
				throw apiError(error, "Failed to load collections");
			}
			return data;
		},
		initialPageParam: undefined as string | undefined,
		getNextPageParam: ({ page_info }) =>
			page_info.has_next_page ? (page_info.end_cursor ?? undefined) : undefined,
	});
	const { error } = query;
	const collections = query.data?.pages.flatMap((page) => page.items);

	return (
		<div className="container mx-auto p-4">
			<h1 className="mb-6 text-2xl font-bold">Collections</h1>
			{error && !query.isFetchNextPageError && (
				<LoadError message={error.message} onRetry={() => query.refetch()} />
			)}
			{query.isLoading && <ListLoading />}
			{collections?.length === 0 && (
				<p className="text-muted-foreground">
					No collections yet. Films that belong to a series appear here once
					their details have been fetched.
				</p>
			)}
			{collections && collections.length > 0 && (
				<>
					<ul className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-6">
						{collections.map((collection) => (
							<li key={collection.id}>
								<Link
									to="/collections/$id"
									params={{ id: collection.id }}
									className="group block rounded-md"
								>
									<Poster
										name={collection.name}
										path={collection.poster_url}
										details={countOf(collection.movie_count, "film")}
									/>
								</Link>
							</li>
						))}
					</ul>
					<LoadMore query={query} />
				</>
			)}
		</div>
	);
}

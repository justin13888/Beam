import { queryOptions, useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { ListLoading } from "@/components/ListStatus";
import { NotFoundPage } from "@/components/NotFoundPage";
import { RouteError } from "@/components/RouteError";
import { TitleCard } from "@/components/TitleCard";
import { usePageTitle } from "@/hooks/usePageTitle";
import { apiClient } from "@/lib/apiClient";
import { artworkSrc } from "@/lib/artwork";
import { countOf } from "@/lib/mediaLabels";
import { apiError } from "@/lib/problem";
import { requireSignIn } from "@/lib/routeGuards";

const collectionQueryOptions = (id: string) =>
	queryOptions({
		queryKey: ["collections", id],
		queryFn: async () => {
			const { data, error, response } = await apiClient.GET(
				"/v1/collections/{id}",
				{ params: { path: { id } }, credentials: "include" },
			);
			if (response.status === 404) return null;
			if (error || data === undefined) {
				throw apiError(error, "Failed to load the collection");
			}
			return data;
		},
	});

export const Route = createFileRoute("/collections/$id")({
	beforeLoad: requireSignIn,
	loader: ({ context: { queryClient }, params: { id } }) =>
		queryClient.ensureQueryData({
			...collectionQueryOptions(id),
			revalidateIfStale: true,
		}),
	errorComponent: RouteError,
	pendingComponent: ListLoading,
	component: CollectionPage,
});

function CollectionPage() {
	const { id } = Route.useParams();
	const { data: collection } = useQuery({
		...collectionQueryOptions(id),
		// The loader has just asked.
		refetchOnMount: false,
	});
	usePageTitle(collection?.name ?? "Collection not found");
	if (!collection) {
		return (
			<NotFoundPage heading="Collection not found">
				None of its films are in a library you can watch, or it has been
				removed.
			</NotFoundPage>
		);
	}

	const backdrop = artworkSrc(collection.backdrop_url);
	return (
		<div className="container mx-auto p-4">
			{backdrop && (
				<img
					src={backdrop}
					alt=""
					className="mb-4 h-40 w-full rounded-md object-cover sm:h-64 lg:h-80"
				/>
			)}
			<h1 className="text-3xl font-bold break-words">{collection.name}</h1>
			<p className="mt-1 mb-6 text-sm text-muted-foreground">
				{countOf(collection.movies.length, "film")}, in release order
			</p>
			<ol
				aria-label="Films"
				className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-6"
			>
				{collection.movies.map((movie) => (
					<li key={movie.id}>
						<TitleCard media={{ media_type: "movie", ...movie }} />
					</li>
				))}
			</ol>
		</div>
	);
}

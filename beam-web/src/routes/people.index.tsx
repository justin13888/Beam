import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { createFileRoute, Link, useNavigate } from "@tanstack/react-router";
import { Search as SearchIcon } from "lucide-react";
import { ListLoading, LoadError, LoadMore } from "@/components/ListStatus";
import { RouteError } from "@/components/RouteError";
import { Poster } from "@/components/TitleCard";
import { usePageTitle } from "@/hooks/usePageTitle";
import { useUrlText } from "@/hooks/useUrlText";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";
import { requireSignIn } from "@/lib/routeGuards";

const PAGE_SIZE = 48;

export const Route = createFileRoute("/people/")({
	validateSearch: (search: Record<string, unknown>): { q?: string } => ({
		q: typeof search.q === "string" ? search.q : undefined,
	}),
	beforeLoad: requireSignIn,
	errorComponent: RouteError,
	component: PeoplePage,
});

function PeoplePage() {
	const { q } = Route.useSearch();
	const navigate = useNavigate({ from: Route.fullPath });
	const [text, setText] = useUrlText(q ?? "", (typed) => {
		void navigate({ search: { q: typed || undefined }, replace: true });
		return typed;
	});
	usePageTitle("People");

	const query = useInfiniteQuery({
		queryKey: ["people", "search", q],
		queryFn: async ({ pageParam }) => {
			const { data, error } = await apiClient.GET("/v1/people", {
				params: {
					query: { query: q || undefined, first: PAGE_SIZE, after: pageParam },
				},
				credentials: "include",
			});
			if (error || data === undefined) {
				throw apiError(error, "Failed to search people");
			}
			return data;
		},
		initialPageParam: undefined as string | undefined,
		getNextPageParam: ({ page_info }) =>
			page_info.has_next_page ? (page_info.end_cursor ?? undefined) : undefined,
		// The people on screen stay there until the new ones arrive.
		placeholderData: keepPreviousData,
	});
	const { error, isPlaceholderData } = query;
	const people = query.data?.pages.flatMap((page) => page.items) ?? [];

	return (
		<div className="container mx-auto p-4">
			<h1 className="mb-6 text-2xl font-bold">People</h1>
			<div className="relative mb-6">
				<SearchIcon
					size={16}
					className="absolute top-1/2 left-3 -translate-y-1/2 text-muted-foreground"
					aria-hidden
				/>
				<input
					type="search"
					aria-label="Search people"
					value={text}
					onChange={(event) => setText(event.target.value)}
					placeholder="Search cast and crew..."
					className="w-full rounded-md border border-input bg-muted py-2 pr-3 pl-10 text-sm placeholder:text-muted-foreground"
				/>
			</div>

			{error && !query.isFetchNextPageError && (
				<LoadError message={error.message} onRetry={() => query.refetch()} />
			)}
			{query.isLoading ? (
				<ListLoading />
			) : people.length > 0 ? (
				<div
					aria-busy={isPlaceholderData}
					className={isPlaceholderData ? "opacity-60" : undefined}
				>
					<ul className="grid grid-cols-3 gap-4 sm:grid-cols-4 md:grid-cols-6 lg:grid-cols-8">
						{people.map((person) => (
							<li key={person.id}>
								<Link
									to="/people/$id"
									params={{ id: person.id }}
									className="group block rounded-md"
								>
									<Poster name={person.name} path={person.profile_url} />
								</Link>
							</li>
						))}
					</ul>
					<LoadMore query={query} />
				</div>
			) : (
				!error && (
					<p role="status" className="text-muted-foreground">
						{q
							? `No one called "${q}" is in your libraries.`
							: "No people yet. The cast and crew of your titles appear here once their details have been fetched."}
					</p>
				)
			)}
		</div>
	);
}

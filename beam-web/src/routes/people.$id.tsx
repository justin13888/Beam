import { queryOptions, useQuery } from "@tanstack/react-query";
import { createFileRoute, Link } from "@tanstack/react-router";
import { useId } from "react";
import type { components } from "@/api.gen";
import { ListLoading } from "@/components/ListStatus";
import { NotFoundPage } from "@/components/NotFoundPage";
import { RouteError } from "@/components/RouteError";
import { Poster } from "@/components/TitleCard";
import { usePageTitle } from "@/hooks/usePageTitle";
import { apiClient } from "@/lib/apiClient";
import { artworkSrc } from "@/lib/artwork";
import { foldRoles } from "@/lib/credits";
import { displayTitle, joinDetails } from "@/lib/mediaLabels";
import { apiError } from "@/lib/problem";
import { requireSignIn } from "@/lib/routeGuards";

type CreditedTitle = components["schemas"]["CreditedTitle"];

const personQueryOptions = (id: string) =>
	queryOptions({
		queryKey: ["people", id],
		queryFn: async () => {
			const { data, error, response } = await apiClient.GET("/v1/people/{id}", {
				params: { path: { id } },
				credentials: "include",
			});
			if (response.status === 404) return null;
			if (error || data === undefined) {
				throw apiError(error, "Failed to load the person");
			}
			return data;
		},
	});

export const Route = createFileRoute("/people/$id")({
	beforeLoad: requireSignIn,
	loader: ({ context: { queryClient }, params: { id } }) =>
		queryClient.ensureQueryData({
			...personQueryOptions(id),
			revalidateIfStale: true,
		}),
	errorComponent: RouteError,
	pendingComponent: ListLoading,
	component: PersonPage,
});

function PersonPage() {
	const { id } = Route.useParams();
	const { data: person } = useQuery({
		...personQueryOptions(id),
		// The loader has just asked.
		refetchOnMount: false,
	});
	usePageTitle(person?.name ?? "Person not found");
	if (!person) {
		return (
			<NotFoundPage heading="Person not found">
				They are not credited on anything in a library you can watch.
			</NotFoundPage>
		);
	}

	const portrait = artworkSrc(person.profile_url);
	return (
		<div className="container mx-auto p-4">
			<div className="flex items-center gap-4 sm:gap-6">
				{portrait && (
					<img
						src={portrait}
						alt={person.name}
						className="w-24 rounded-md object-cover sm:w-36"
					/>
				)}
				<h1 className="min-w-0 text-3xl font-bold break-words">
					{person.name}
				</h1>
			</div>
			<Filmography
				heading="Cast"
				credits={person.cast.map(({ title, character }) => ({
					id: title.id,
					subject: title,
					role: character,
				}))}
			/>
			<Filmography
				heading="Crew"
				credits={person.crew.map(({ title, job }) => ({
					id: title.id,
					subject: title,
					role: job,
				}))}
			/>
		</div>
	);
}

function Filmography({
	heading,
	credits,
}: {
	heading: string;
	credits: Parameters<typeof foldRoles<CreditedTitle>>[0];
}) {
	const headingId = useId();
	const titles = foldRoles(credits);
	if (titles.length === 0) return null;
	return (
		<section aria-labelledby={headingId} className="mt-8">
			<h2 id={headingId} className="mb-3 text-xl font-semibold">
				{heading}
			</h2>
			<ul className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-6">
				{titles.map(({ id, subject: title, roles }) => (
					<li key={id}>
						<Link
							to="/media/$id"
							params={{ id }}
							className="group block rounded-md"
						>
							<Poster
								name={displayTitle(title.title)}
								path={title.poster_url}
								details={joinDetails(title.year?.toString(), roles.join(", "))}
							/>
						</Link>
					</li>
				))}
			</ul>
		</section>
	);
}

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
				titles={byTitle(
					person.cast.map(({ title, character }) => ({
						title,
						role: character,
					})),
				)}
			/>
			<Filmography
				heading="Crew"
				titles={byTitle(
					person.crew.map(({ title, job }) => ({ title, role: job })),
				)}
			/>
		</div>
	);
}

/** Each title once, in the order given, with every role the person has on it. */
function byTitle(
	credits: { title: CreditedTitle; role: string | null | undefined }[],
) {
	const titles = new Map<string, { title: CreditedTitle; roles: string[] }>();
	for (const { title, role } of credits) {
		const credited = titles.get(title.id) ?? { title, roles: [] };
		if (role && !credited.roles.includes(role)) credited.roles.push(role);
		titles.set(title.id, credited);
	}
	return [...titles.values()];
}

function Filmography({
	heading,
	titles,
}: {
	heading: string;
	titles: ReturnType<typeof byTitle>;
}) {
	const id = useId();
	if (titles.length === 0) return null;
	return (
		<section aria-labelledby={id} className="mt-8">
			<h2 id={id} className="mb-3 text-xl font-semibold">
				{heading}
			</h2>
			<ul className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-6">
				{titles.map(({ title, roles }) => (
					<li key={title.id}>
						<Link
							to="/media/$id"
							params={{ id: title.id }}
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

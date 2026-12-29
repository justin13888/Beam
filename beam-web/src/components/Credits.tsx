import { Link } from "@tanstack/react-router";
import { useId, useState } from "react";
import type { components } from "@/api.gen";
import { Poster } from "@/components/TitleCard";
import { Button } from "@/components/ui/button";

type Schemas = components["schemas"];

/** How much of the cast shows before it is asked for: two rows on a desktop. */
const LEADING_CAST = 12;

/** A title's cast and key crew, each leading to the person's page. Nothing is
 * shown for a title whose credits are not known. */
export function Credits({
	cast,
	crew,
}: {
	cast: Schemas["CastCredit"][];
	crew: Schemas["CrewCredit"][];
}) {
	const [isWhole, setIsWhole] = useState(false);
	const castHeading = useId();
	const crewHeading = useId();
	const shown = isWhole ? cast : cast.slice(0, LEADING_CAST);

	return (
		<>
			{cast.length > 0 && (
				<section aria-labelledby={castHeading} className="mt-8">
					<h2 id={castHeading} className="mb-3 text-xl font-semibold">
						Cast
					</h2>
					<ul className="grid grid-cols-3 gap-4 sm:grid-cols-4 lg:grid-cols-6">
						{shown.map((credit) => (
							<li key={`${credit.person_id} ${credit.character}`}>
								<Link
									to="/people/$id"
									params={{ id: credit.person_id }}
									className="group block rounded-md"
								>
									<Poster
										name={credit.name}
										path={credit.profile_url}
										details={credit.character ?? undefined}
									/>
								</Link>
							</li>
						))}
					</ul>
					{shown.length < cast.length && (
						<Button
							variant="outline"
							size="sm"
							className="mt-4"
							onClick={() => setIsWhole(true)}
						>
							Show all {cast.length}
						</Button>
					)}
				</section>
			)}
			{crew.length > 0 && (
				<section aria-labelledby={crewHeading} className="mt-8">
					<h2 id={crewHeading} className="mb-3 text-xl font-semibold">
						Crew
					</h2>
					<ul className="grid gap-x-6 gap-y-3 sm:grid-cols-2 lg:grid-cols-4">
						{byPerson(crew).map(({ id, name, jobs }) => (
							<li key={id}>
								<Link
									to="/people/$id"
									params={{ id }}
									className="font-medium text-link hover:underline"
								>
									{name}
								</Link>
								<p className="text-sm text-muted-foreground">
									{jobs.join(", ")}
								</p>
							</li>
						))}
					</ul>
				</section>
			)}
		</>
	);
}

/** The crew with each person once, under all their jobs: whoever wrote and
 * directed a film is credited once for each. */
function byPerson(crew: Schemas["CrewCredit"][]) {
	const people = new Map<
		string,
		{ id: string; name: string; jobs: string[] }
	>();
	for (const { person_id: id, name, job } of crew) {
		const person = people.get(id) ?? { id, name, jobs: [] };
		if (!person.jobs.includes(job)) person.jobs.push(job);
		people.set(id, person);
	}
	return [...people.values()];
}

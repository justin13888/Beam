import { Link } from "@tanstack/react-router";
import { useId, useState } from "react";
import type { components } from "@/api.gen";
import { Poster } from "@/components/TitleCard";
import { Button } from "@/components/ui/button";
import { foldRoles } from "@/lib/credits";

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
	const people = foldRoles(
		cast.map((credit) => ({
			id: credit.person_id,
			subject: credit,
			role: credit.character,
		})),
	);
	const shown = isWhole ? people : people.slice(0, LEADING_CAST);

	return (
		<>
			{people.length > 0 && (
				<section aria-labelledby={castHeading} className="mt-8">
					<h2 id={castHeading} className="mb-3 text-xl font-semibold">
						Cast
					</h2>
					<ul className="grid grid-cols-3 gap-4 sm:grid-cols-4 lg:grid-cols-6">
						{shown.map(({ id, subject, roles }) => (
							<li key={id}>
								<Link
									to="/people/$id"
									params={{ id }}
									className="group block rounded-md"
								>
									<Poster
										name={subject.name}
										path={subject.profile_url}
										details={roles.join(", ")}
									/>
								</Link>
							</li>
						))}
					</ul>
					{shown.length < people.length && (
						<Button
							variant="outline"
							size="sm"
							className="mt-4"
							onClick={() => setIsWhole(true)}
						>
							Show all {people.length}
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
						{foldRoles(
							crew.map((credit) => ({
								id: credit.person_id,
								subject: credit.name,
								role: credit.job,
							})),
						).map(({ id, subject, roles }) => (
							<li key={id}>
								<Link
									to="/people/$id"
									params={{ id }}
									className="font-medium text-link hover:underline"
								>
									{subject}
								</Link>
								<p className="text-sm text-muted-foreground">
									{roles.join(", ")}
								</p>
							</li>
						))}
					</ul>
				</section>
			)}
		</>
	);
}

import { Link } from "@tanstack/react-router";
import type { components } from "@/api.gen";
import { artworkSrc } from "@/lib/artwork";
import {
	countOf,
	displayTitle,
	formatRuntime,
	joinDetails,
	posterPath,
} from "@/lib/mediaLabels";

/** A title in a grid or a row: its poster, linking to its page. */
export function TitleCard({
	media,
}: {
	media: components["schemas"]["MediaMetadata"];
}) {
	const title = displayTitle(media.title);
	return (
		<Link
			to="/media/$id"
			params={{ id: media.id }}
			className="group block rounded-md"
		>
			<Poster
				name={title}
				path={posterPath(media)}
				details={
					media.media_type === "movie"
						? joinDetails(
								"Movie",
								media.year?.toString(),
								formatRuntime(media.runtime_mins),
							)
						: joinDetails(
								"Show",
								media.year?.toString(),
								media.season_count > 0 && countOf(media.season_count, "season"),
							)
				}
			/>
		</Link>
	);
}

/** What a card in a grid shows, inside the link it is: its picture, or its
 * name where there is none, over its name and `details`. */
export function Poster({
	name,
	path,
	details,
}: {
	name: string;
	/** The picture's path, as the API gives it. */
	path: string | null | undefined;
	details?: string;
}) {
	const picture = artworkSrc(path);
	return (
		<>
			<div className="aspect-2/3 w-full overflow-hidden rounded-md bg-muted">
				{picture ? (
					<img
						src={picture}
						alt={name}
						loading="lazy"
						className="h-full w-full object-cover transition-transform group-hover:scale-105"
					/>
				) : (
					<div
						aria-hidden
						className="flex h-full items-center justify-center p-3 text-center text-sm text-muted-foreground"
					>
						{name}
					</div>
				)}
			</div>
			<h3 className="mt-2 line-clamp-2 text-sm font-medium">{name}</h3>
			{details && <p className="text-xs text-muted-foreground">{details}</p>}
		</>
	);
}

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
	const poster = artworkSrc(posterPath(media));
	return (
		<Link
			to="/media/$id"
			params={{ id: media.id }}
			className="group block rounded-md"
		>
			<div className="aspect-2/3 w-full overflow-hidden rounded-md bg-muted">
				{poster ? (
					<img
						src={poster}
						alt={title}
						loading="lazy"
						className="h-full w-full object-cover transition-transform group-hover:scale-105"
					/>
				) : (
					<div
						aria-hidden
						className="flex h-full items-center justify-center p-3 text-center text-sm text-muted-foreground"
					>
						{title}
					</div>
				)}
			</div>
			<h3 className="mt-2 line-clamp-2 text-sm font-medium">{title}</h3>
			<p className="text-xs text-muted-foreground">
				{media.media_type === "movie"
					? joinDetails(
							"Movie",
							media.year?.toString(),
							formatRuntime(media.runtime_mins),
						)
					: joinDetails(
							"Show",
							media.year?.toString(),
							media.season_count > 0 && countOf(media.season_count, "season"),
						)}
			</p>
		</Link>
	);
}

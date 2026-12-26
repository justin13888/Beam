import { useId, useState } from "react";
import type { components } from "@/api.gen";
import { WatchedButton } from "@/components/WatchedButton";
import { artworkSrc } from "@/lib/artwork";
import { formatRuntime, joinDetails } from "@/lib/mediaLabels";
import { watchedOf } from "@/lib/watched";

type SeasonMetadata = components["schemas"]["SeasonMetadata"];
type EpisodeMetadata = components["schemas"]["EpisodeMetadata"];

function seasonName(season: SeasonMetadata): string {
	return season.season_number === 0
		? "Specials"
		: `Season ${season.season_number}`;
}

/** The season a show opens on: the first the viewer has not finished, leaving
 * specials for them to ask for, else the first there is. */
function openingSeason(seasons: SeasonMetadata[]): SeasonMetadata | undefined {
	const numbered = seasons.filter((s) => s.season_number > 0);
	return (
		numbered.find((s) => !watchedOf(s.episodes).isWatched) ??
		numbered[0] ??
		seasons[0]
	);
}

/** One season of a show at a time, and the way to the others. */
export function EpisodeList({
	seasons,
	activeEpisodeId,
	onSelect,
	onSetWatched,
	isMarking,
}: {
	seasons: SeasonMetadata[];
	activeEpisodeId: string | null;
	onSelect: (episode: EpisodeMetadata) => void;
	/** Mark an episode or a season, by its id. */
	onSetWatched: (id: string, watched: boolean) => void;
	/** Whether a mark is on its way to the server. */
	isMarking: boolean;
}) {
	const pickerId = useId();
	const seasonOfActive = seasons.find((s) =>
		s.episodes.some((e) => e.id === activeEpisodeId),
	);
	const [seasonId, setSeasonId] = useState(
		() => (seasonOfActive ?? openingSeason(seasons))?.id,
	);
	// Playback moving on to another season takes the list with it.
	const [followed, setFollowed] = useState(activeEpisodeId);
	if (followed !== activeEpisodeId) {
		setFollowed(activeEpisodeId);
		if (seasonOfActive) setSeasonId(seasonOfActive.id);
	}

	const season = seasons.find((s) => s.id === seasonId) ?? seasons[0];
	if (!season) {
		return <p className="text-muted-foreground">No episodes yet.</p>;
	}
	const watched = watchedOf(season.episodes);

	return (
		<section aria-label="Episodes">
			<div className="mb-3 flex flex-wrap items-center gap-3">
				{seasons.length > 1 ? (
					<>
						<label htmlFor={pickerId} className="sr-only">
							Season
						</label>
						<select
							id={pickerId}
							value={season.id}
							onChange={(e) => setSeasonId(e.target.value)}
							className="rounded-md border border-input bg-muted px-3 py-1.5 font-semibold"
						>
							{seasons.map((s) => (
								<option key={s.id} value={s.id}>
									{seasonName(s)}
								</option>
							))}
						</select>
					</>
				) : (
					<h2 className="text-xl font-semibold">{seasonName(season)}</h2>
				)}
				<span className="text-sm text-muted-foreground">
					{watched.count} of {watched.total} watched
				</span>
				<WatchedButton
					isWatched={watched.isWatched}
					subject="season"
					disabled={isMarking || watched.total === 0}
					onToggle={(next) => onSetWatched(season.id, next)}
				/>
			</div>
			<ul className="divide-y divide-border">
				{season.episodes.map((episode) => (
					<EpisodeRow
						key={episode.id}
						episode={episode}
						isActive={episode.id === activeEpisodeId}
						onSelect={() => onSelect(episode)}
						onSetWatched={(next) => onSetWatched(episode.id, next)}
						isMarking={isMarking}
					/>
				))}
			</ul>
		</section>
	);
}

function EpisodeRow({
	episode,
	isActive,
	onSelect,
	onSetWatched,
	isMarking,
}: {
	episode: EpisodeMetadata;
	isActive: boolean;
	onSelect: () => void;
	onSetWatched: (watched: boolean) => void;
	isMarking: boolean;
}) {
	const { played, position_secs, duration_secs } = episode.user_state;
	const thumbnail = artworkSrc(episode.thumbnail_url);
	const progress =
		duration_secs && position_secs > 0
			? Math.min(1, position_secs / duration_secs)
			: 0;
	return (
		<li
			className={`flex items-center gap-2 rounded-md pr-2 ${isActive ? "bg-muted" : ""}`}
		>
			<button
				type="button"
				disabled={!episode.file_id}
				aria-current={isActive || undefined}
				onClick={onSelect}
				className="flex min-w-0 flex-1 items-start gap-3 rounded-md px-2 py-3 text-left enabled:hover:bg-accent"
			>
				{/* A list where some rows had a picture and some did not would not
				    line up. */}
				<span className="relative block aspect-video w-24 shrink-0 overflow-hidden rounded bg-muted sm:w-32">
					{thumbnail && (
						<img
							src={thumbnail}
							alt=""
							loading="lazy"
							className="h-full w-full object-cover"
						/>
					)}
					{progress > 0 && (
						<span className="absolute inset-x-0 bottom-0 h-1 bg-accent">
							<span
								className="block h-full bg-link"
								style={{ width: `${progress * 100}%` }}
							/>
						</span>
					)}
				</span>
				<span className="min-w-0 flex-1">
					<span className="block">
						<span className="text-muted-foreground">
							{episode.episode_number}.
						</span>{" "}
						<span>{episode.title}</span>
					</span>
					<span className="block text-xs text-muted-foreground">
						{joinDetails(
							formatRuntime((episode.duration_secs ?? 0) / 60),
							episode.air_date && formatAirDate(episode.air_date),
							played && "Watched",
							!episode.file_id && "No file",
						)}
					</span>
					{episode.description && (
						<span className="mt-1 line-clamp-3 text-sm text-muted-foreground">
							{episode.description}
						</span>
					)}
				</span>
			</button>
			<WatchedButton
				isIconOnly
				isWatched={played}
				subject={`episode ${episode.episode_number}`}
				disabled={isMarking}
				onToggle={onSetWatched}
			/>
		</li>
	);
}

/** A calendar date, which is the same day wherever it is read. */
function formatAirDate(date: string): string {
	return new Date(`${date}T00:00:00Z`).toLocaleDateString(undefined, {
		dateStyle: "medium",
		timeZone: "UTC",
	});
}

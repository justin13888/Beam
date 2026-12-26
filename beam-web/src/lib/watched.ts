import type { components } from "@/api.gen";

type EpisodeMetadata = components["schemas"]["EpisodeMetadata"];

/** How much of a season or a show is watched. Counted from its episodes, whose
 * state the page keeps current while one plays, so the two never disagree;
 * the server's own count follows the same rule. */
export function watchedOf(
	episodes: readonly Pick<EpisodeMetadata, "user_state">[],
): { count: number; total: number; isWatched: boolean } {
	const total = episodes.length;
	const count = episodes.filter((e) => e.user_state.played).length;
	return { count, total, isWatched: total > 0 && count === total };
}

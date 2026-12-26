/**
 * Pure up-next resolution for series playback (auto-advance on player end).
 *
 * These are minimal structural shapes -- the generated `SeasonMetadata` /
 * `EpisodeMetadata` API types satisfy them, so callers can pass
 * `show.seasons` straight in while tests stay free of generated types.
 */
export interface UpNextEpisode {
	id: string;
	episode_number: number;
	/** Identifier of the streamable file backing this episode, if any. */
	file_id?: string | null;
}

/** An episode with the file the viewer last played of it, which need not be
 * its primary one. */
export interface PlayedEpisode extends UpNextEpisode {
	user_state: { last_file_id?: string | null };
}

/**
 * The episode a link opens: the one it names, else the one its file belongs
 * to. A link from continue-watching or history names both; an older one names
 * only the file, which is matched against the version the viewer last played
 * and then each episode's primary version. Null when neither is in the show.
 */
export function linkedEpisode<E extends PlayedEpisode>(
	seasons: readonly UpNextSeason<E>[],
	link: { episodeId?: string; fileId?: string },
): E | null {
	const episodes = seasons.flatMap((season) => season.episodes);
	const { episodeId, fileId } = link;
	return (
		episodes.find((e) => e.id === episodeId) ??
		(fileId === undefined
			? null
			: (episodes.find((e) => e.user_state.last_file_id === fileId) ??
				episodes.find((e) => e.file_id === fileId))) ??
		null
	);
}

export interface UpNextSeason<E extends UpNextEpisode = UpNextEpisode> {
	season_number: number;
	episodes: readonly E[];
}

/**
 * Resolve the episode to auto-advance to once `currentEpisodeId` finishes:
 * the next episode in season/episode order that has a playable file,
 * crossing season boundaries and skipping file-less episodes, and those the
 * current one's file also holds (`S01E01-E03`), which have just been played.
 *
 * Returns `null` when there is nothing to advance to: the current episode
 * is the last one, every later episode is file-less, or the current episode
 * id isn't found in `seasons` at all.
 */
export function nextPlayableEpisode<E extends UpNextEpisode>(
	seasons: readonly UpNextSeason<E>[],
	currentEpisodeId: string | null | undefined,
): E | null {
	if (!currentEpisodeId) return null;

	// Sort defensively rather than trusting input order -- the helper is
	// pure and cheap, and a mis-ordered payload must not skip episodes.
	const ordered = [...seasons]
		.sort((a, b) => a.season_number - b.season_number)
		.flatMap((season) =>
			[...season.episodes].sort((a, b) => a.episode_number - b.episode_number),
		);

	const currentIndex = ordered.findIndex((e) => e.id === currentEpisodeId);
	if (currentIndex === -1) return null;
	const currentFileId = ordered[currentIndex].file_id;

	for (let i = currentIndex + 1; i < ordered.length; i++) {
		const candidate = ordered[i];
		if (candidate.file_id && candidate.file_id !== currentFileId) {
			return candidate;
		}
	}
	return null;
}

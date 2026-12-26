import type { components } from "@/api.gen";

type Schemas = components["schemas"];
type MediaEnrichment = Schemas["MediaEnrichment"];
type MetadataField = Schemas["MetadataField"];

/** Every query over titles' enrichment, the lists and single titles alike. */
export const ENRICHMENT_KEY = ["admin", "enrichment"] as const;
export const titleKey = (mediaId: string) =>
	[...ENRICHMENT_KEY, "title", mediaId] as const;

export const STATUS_LABELS: Record<Schemas["EnrichmentStatus"], string> = {
	pending: "Pending",
	enriched: "Enriched",
	unmatched: "Unmatched",
	failed: "Failed",
};

export const KIND_LABELS: Record<Schemas["TitleKind"], string> = {
	movie: "Movie",
	show: "Show",
};

const PIN_SOURCES: Record<Schemas["PinSource"], string> = {
	admin: "an administrator",
	nfo: "an NFO file",
};

export const FIELD_LABELS: Record<MetadataField, string> = {
	title: "Title",
	original_title: "Original title",
	description: "Description",
	year: "Year",
	release_date: "Release date",
	runtime: "Runtime",
	poster: "Poster",
	backdrop: "Backdrop",
	rating: "Rating",
	genres: "Genres",
};

/** The fields a title has to lock, in the order they are listed and sent. The
 * server refuses a show's release date and runtime: it has neither. */
export function lockableFields(kind: MediaEnrichment["kind"]): MetadataField[] {
	const fields = Object.keys(FIELD_LABELS) as MetadataField[];
	return kind === "movie"
		? fields
		: fields.filter((field) => field !== "release_date" && field !== "runtime");
}

export function titleWithYear({
	title,
	year,
}: {
	title: string;
	year?: number | null;
}): string {
	return year == null ? title : `${title} (${year})`;
}

export function percent(fraction: number): string {
	return `${Math.round(fraction * 100)}%`;
}

/** What the title is matched to and who said so, or `null` for nothing. */
export function matchSummary({
	pinned_ref,
	pin_source,
	matched_ref,
	match_confidence,
}: MediaEnrichment): string | null {
	if (pinned_ref && pin_source) {
		return `Pinned to ${pinned_ref} by ${PIN_SOURCES[pin_source]}`;
	}
	if (!matched_ref) return null;
	return match_confidence == null
		? `Matched to ${matched_ref}`
		: `Matched to ${matched_ref} (${percent(match_confidence)} sure)`;
}

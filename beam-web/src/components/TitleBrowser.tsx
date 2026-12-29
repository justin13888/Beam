import {
	keepPreviousData,
	useInfiniteQuery,
	useQuery,
} from "@tanstack/react-query";
import {
	ArrowDown,
	ArrowUp,
	Loader2,
	Search as SearchIcon,
	X,
} from "lucide-react";
import type { components } from "@/api.gen";
import { ListLoading, LoadError, LoadMore } from "@/components/ListStatus";
import { TitleCard } from "@/components/TitleCard";
import { useUrlText } from "@/hooks/useUrlText";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";
import { languageName } from "@/lib/startTracks";

type MediaTypeFilter = components["schemas"]["TitleKind"];
type SortOrder = components["schemas"]["SortOrder"];

/** The API's `sort_by` fields that need no search, each with the direction it
 * is most use in first: A-Z and shortest, but newest and best rated. */
const SORTS = {
	title: { label: "Title", order: "asc" },
	date_added: { label: "Date added", order: "desc" },
	year: { label: "Year", order: "desc" },
	rating: { label: "Rating", order: "desc" },
	runtime: { label: "Runtime", order: "asc" },
} as const satisfies Partial<
	Record<
		components["schemas"]["MediaSortField"],
		{ label: string; order: SortOrder }
	>
>;
type SortBy = keyof typeof SORTS;

function parseSortBy(value: unknown): SortBy | undefined {
	return (Object.keys(SORTS) as SortBy[]).find((field) => field === value);
}

/** Minimum-rating choices, on the familiar 0-10 scale shown to users. */
const MIN_RATING_OPTIONS = [6, 7, 8, 9] as const;

const PAGE_SIZE = 48;

/** What a title browser keeps in its route's search parameters. */
export interface TitleSearch {
	q?: string;
	mediaType?: MediaTypeFilter;
	genre?: string;
	yearFrom?: number;
	yearTo?: number;
	/** Minimum rating on a 0-10 scale (the API takes 0-100). */
	minRating?: number;
	/** Language tags, as `GET /v1/languages` lists them. */
	audioLanguage?: string;
	subtitleLanguage?: string;
	/** Unset is the default: best match for a search, else by title. */
	sortBy?: SortBy;
	/** Unset is the direction the sort is most use in. */
	sortOrder?: SortOrder;
}

const MEDIA_TYPE_OPTIONS: { label: string; value?: MediaTypeFilter }[] = [
	{ label: "All", value: undefined },
	{ label: "Movies", value: "movie" },
	{ label: "Shows", value: "show" },
];

/** Coerces a search-param value to an integer within [min, max]; anything
 * else (missing, non-numeric, fractional, out of range) is dropped. */
function coerceInt(
	value: unknown,
	min: number,
	max: number,
): number | undefined {
	const n =
		typeof value === "number"
			? value
			: typeof value === "string" && value !== ""
				? Number(value)
				: Number.NaN;
	return Number.isInteger(n) && n >= min && n <= max ? n : undefined;
}

/** Parses a year text-input value; empty/invalid input means "no filter". */
function parseYearInput(value: string): number | undefined {
	return coerceInt(value.trim(), 1, 9999);
}

/** A language tag as the filters send it: two or three letters. */
function parseLanguage(value: unknown): string | undefined {
	return typeof value === "string" && /^[a-z]{2,3}$/i.test(value)
		? value.toLowerCase()
		: undefined;
}

/** The route's `validateSearch`: anything unusable is dropped, not refused. */
export function parseTitleSearch(search: Record<string, unknown>): TitleSearch {
	return {
		q: typeof search.q === "string" ? search.q : undefined,
		mediaType:
			search.mediaType === "movie" || search.mediaType === "show"
				? search.mediaType
				: undefined,
		genre:
			typeof search.genre === "string" && search.genre !== ""
				? search.genre
				: undefined,
		yearFrom: coerceInt(search.yearFrom, 1, 9999),
		yearTo: coerceInt(search.yearTo, 1, 9999),
		minRating: coerceInt(search.minRating, 1, 10),
		audioLanguage: parseLanguage(search.audioLanguage),
		subtitleLanguage: parseLanguage(search.subtitleLanguage),
		sortBy: parseSortBy(search.sortBy),
		sortOrder:
			search.sortOrder === "asc" || search.sortOrder === "desc"
				? search.sortOrder
				: undefined,
	};
}

/** Narrow navigation contract the browser needs; satisfied by the router's
 * `useNavigate` and trivially fakeable in tests. */
export type TitleNavigate = (opts: {
	search: TitleSearch | ((prev: TitleSearch) => TitleSearch);
	replace?: boolean;
}) => void;

const selectClass =
	"rounded-md border border-border bg-muted px-2 py-1.5 text-xs text-foreground";

/** One language filter, with nothing to choose from hidden like the genres. */
function LanguageSelect({
	label,
	anyLabel,
	languages,
	value,
	onChange,
}: {
	label: string;
	anyLabel: string;
	languages: string[];
	value: string | undefined;
	onChange: (language: string | undefined) => void;
}) {
	// The chosen language stays an option even where no title carries it any
	// more: a filter in force has to be visible to be undone.
	const tags =
		value && !languages.includes(value) ? [...languages, value] : languages;
	if (tags.length === 0) return null;
	const options = tags
		.map((tag) => ({ tag, name: languageName(tag) ?? tag }))
		.sort((a, b) => a.name.localeCompare(b.name));
	return (
		<select
			aria-label={label}
			value={value ?? ""}
			onChange={(e) => onChange(e.target.value || undefined)}
			className={selectClass}
		>
			<option value="">{anyLabel}</option>
			{options.map(({ tag, name }) => (
				<option key={tag} value={tag}>
					{name}
				</option>
			))}
		</select>
	);
}

/**
 * A searchable, filterable grid of titles over `GET /v1/media`: every title the
 * viewer may see, or with `libraryId` that library's alone. Its state lives in
 * the route's search parameters, so a filtered view can be linked to and
 * survives back and forward.
 */
export function TitleBrowser({
	search,
	navigate,
	libraryId,
	emptyMessage,
}: {
	search: TitleSearch;
	navigate: TitleNavigate;
	libraryId?: string;
	/** Shown when there is nothing to browse, filters aside. */
	emptyMessage: string;
}) {
	const {
		q,
		mediaType,
		genre,
		yearFrom,
		yearTo,
		minRating,
		audioLanguage,
		subtitleLanguage,
		sortBy,
		sortOrder,
	} = search;
	/** Change some of the search, in the URL, which is where it lives. */
	const change = (changes: Partial<TitleSearch>) =>
		navigate({ search: (prev) => ({ ...prev, ...changes }), replace: true });

	const [queryText, setQueryText] = useUrlText(q ?? "", (text) => {
		change({ q: text || undefined });
		return text;
	});
	const [yearFromText, setYearFromText] = useUrlText(
		String(yearFrom ?? ""),
		(text) => {
			const year = parseYearInput(text);
			change({ yearFrom: year });
			return String(year ?? "");
		},
	);
	const [yearToText, setYearToText] = useUrlText(
		String(yearTo ?? ""),
		(text) => {
			const year = parseYearInput(text);
			change({ yearTo: year });
			return String(year ?? "");
		},
	);

	// The genre catalog backing the genre <select>. The control is simply
	// hidden when the list is empty or fails to load -- browsing must not
	// break because one filter's vocabulary is unavailable.
	const genresQuery = useQuery({
		queryKey: ["genres"],
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/genres", {
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load genres");
			return data;
		},
		staleTime: 5 * 60 * 1000,
	});
	const genreOptions = genresQuery.data?.items ?? [];

	// The languages of what this browser lists: a library offers its own only.
	const languagesQuery = useQuery({
		queryKey: ["languages", libraryId],
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/languages", {
				params: { query: { library_id: libraryId } },
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load languages");
			return data;
		},
		staleTime: 5 * 60 * 1000,
	});

	// The server sorts by title unless told otherwise, a search included, so
	// ranking by how well a title matches has to be asked for.
	const defaultSort = q ? "relevance" : "title";
	const effectiveSortBy = sortBy ?? defaultSort;
	// Relevance is a distance: ascending is the best match first, and the
	// worst match first is no use to anyone.
	const naturalOrder =
		effectiveSortBy === "relevance" ? "asc" : SORTS[effectiveSortBy].order;
	const effectiveSortOrder =
		effectiveSortBy === "relevance" ? "asc" : (sortOrder ?? naturalOrder);

	const titlesQuery = useInfiniteQuery({
		// Every filter participates in the key: changing any of them refetches
		// from the first page (pagination resets via the new key).
		queryKey: [
			"media",
			"search",
			libraryId,
			q,
			mediaType,
			genre,
			yearFrom,
			yearTo,
			minRating,
			audioLanguage,
			subtitleLanguage,
			effectiveSortBy,
			effectiveSortOrder,
		],
		queryFn: async ({ pageParam }) => {
			const { data, error } = await apiClient.GET("/v1/media", {
				params: {
					query: {
						first: PAGE_SIZE,
						after: pageParam,
						sort_by: effectiveSortBy,
						sort_order: effectiveSortOrder,
						query: q || undefined,
						library_id: libraryId,
						media_type: mediaType,
						genre,
						year_from: yearFrom,
						year_to: yearTo,
						// The server takes the rating on the 0-10 scale the picker shows.
						min_rating: minRating,
						audio_language: audioLanguage,
						subtitle_language: subtitleLanguage,
					},
				},
				credentials: "include",
			});
			if (error || data === undefined) {
				throw apiError(error, "Failed to search media");
			}
			return data;
		},
		initialPageParam: undefined as string | undefined,
		getNextPageParam: (lastPage) =>
			lastPage.page_info.has_next_page
				? (lastPage.page_info.end_cursor ?? undefined)
				: undefined,
		// The titles on screen stay there until the new ones arrive.
		placeholderData: keepPreviousData,
	});
	const { data, error, isFetching, isPlaceholderData } = titlesQuery;

	const titles = data?.pages.flatMap((page) => page.items) ?? [];

	const hasActiveFilters =
		mediaType !== undefined ||
		genre !== undefined ||
		yearFrom !== undefined ||
		yearTo !== undefined ||
		minRating !== undefined ||
		audioLanguage !== undefined ||
		subtitleLanguage !== undefined ||
		sortBy !== undefined ||
		sortOrder !== undefined;

	const clearFilters = () => {
		// The URL may not have heard of them yet.
		setYearFromText("");
		setYearToText("");
		navigate({
			search: (prev) => ({ q: prev.q || undefined }),
			replace: true,
		});
	};

	return (
		<div>
			<div className="mb-3 flex flex-col gap-3 sm:flex-row sm:items-center">
				<div className="relative flex-1">
					<SearchIcon
						size={16}
						className="absolute top-1/2 left-3 -translate-y-1/2 text-muted-foreground"
						aria-hidden
					/>
					<input
						type="search"
						aria-label="Search titles"
						value={queryText}
						onChange={(e) => setQueryText(e.target.value)}
						placeholder="Search titles..."
						className="w-full rounded-md border border-input bg-muted py-2 pr-10 pl-10 text-sm placeholder:text-muted-foreground"
					/>
					{isFetching && (
						<Loader2
							size={16}
							className="absolute top-1/2 right-3 -translate-y-1/2 animate-spin text-muted-foreground"
							aria-hidden
						/>
					)}
				</div>
				<fieldset
					aria-label="Type"
					className="flex w-fit overflow-hidden rounded-lg border border-border"
				>
					{MEDIA_TYPE_OPTIONS.map((opt) => (
						<button
							key={opt.label}
							type="button"
							aria-pressed={mediaType === opt.value}
							onClick={() => change({ mediaType: opt.value })}
							className={`px-3 py-1.5 text-xs font-medium transition-colors focus-visible:-outline-offset-2 ${
								mediaType === opt.value
									? "bg-primary text-primary-foreground"
									: "bg-muted text-muted-foreground hover:bg-accent hover:text-foreground"
							}`}
						>
							{opt.label}
						</button>
					))}
				</fieldset>
			</div>

			<div className="mb-6 flex flex-wrap items-center gap-2">
				{genreOptions.length > 0 && (
					<select
						aria-label="Genre"
						value={genre ?? ""}
						onChange={(e) => change({ genre: e.target.value || undefined })}
						className={selectClass}
					>
						<option value="">All genres</option>
						{genreOptions.map((name) => (
							<option key={name} value={name}>
								{name}
							</option>
						))}
					</select>
				)}
				<LanguageSelect
					label="Audio language"
					anyLabel="Any audio"
					languages={languagesQuery.data?.audio_languages ?? []}
					value={audioLanguage}
					onChange={(language) => change({ audioLanguage: language })}
				/>
				<LanguageSelect
					label="Subtitle language"
					anyLabel="Any subtitles"
					languages={languagesQuery.data?.subtitle_languages ?? []}
					value={subtitleLanguage}
					onChange={(language) => change({ subtitleLanguage: language })}
				/>
				<input
					type="number"
					aria-label="Year from"
					value={yearFromText}
					onChange={(e) => setYearFromText(e.target.value)}
					placeholder="Year from"
					min={1}
					max={9999}
					className={`w-24 ${selectClass} placeholder:text-muted-foreground`}
				/>
				<input
					type="number"
					aria-label="Year to"
					value={yearToText}
					onChange={(e) => setYearToText(e.target.value)}
					placeholder="Year to"
					min={1}
					max={9999}
					className={`w-24 ${selectClass} placeholder:text-muted-foreground`}
				/>
				<select
					aria-label="Minimum rating"
					value={minRating ?? ""}
					onChange={(e) =>
						change({ minRating: coerceInt(e.target.value, 1, 10) })
					}
					className={selectClass}
				>
					<option value="">Any rating</option>
					{MIN_RATING_OPTIONS.map((rating) => (
						<option key={rating} value={rating}>
							{rating}+
						</option>
					))}
				</select>
				<select
					aria-label="Sort by"
					value={effectiveSortBy}
					onChange={(e) => {
						const picked = parseSortBy(e.target.value);
						// Each sort starts in its own direction.
						change({
							sortBy: picked === defaultSort ? undefined : picked,
							sortOrder: undefined,
						});
					}}
					className={selectClass}
				>
					{q && <option value="relevance">Best match</option>}
					{Object.entries(SORTS).map(([field, { label }]) => (
						<option key={field} value={field}>
							{label}
						</option>
					))}
				</select>
				{effectiveSortBy !== "relevance" && (
					<button
						type="button"
						aria-label={`Sort direction: ${effectiveSortOrder === "asc" ? "ascending" : "descending"}`}
						onClick={() => {
							const flipped = effectiveSortOrder === "asc" ? "desc" : "asc";
							change({
								sortOrder: flipped === naturalOrder ? undefined : flipped,
							});
						}}
						className={`${selectClass} inline-flex items-center gap-1 hover:bg-accent`}
					>
						{effectiveSortOrder === "asc" ? (
							<ArrowUp size={12} aria-hidden />
						) : (
							<ArrowDown size={12} aria-hidden />
						)}
						{effectiveSortOrder === "asc" ? "Asc" : "Desc"}
					</button>
				)}
				{hasActiveFilters && (
					<button
						type="button"
						onClick={clearFilters}
						className="inline-flex items-center gap-1 rounded-md px-2 py-1.5 text-xs font-medium text-muted-foreground transition-colors hover:bg-accent hover:text-foreground"
					>
						<X size={12} aria-hidden />
						Clear filters
					</button>
				)}
			</div>

			{error && !titlesQuery.isFetchNextPageError && (
				<LoadError
					message={error.message}
					onRetry={() => titlesQuery.refetch()}
				/>
			)}
			{titlesQuery.isLoading ? (
				<ListLoading />
			) : titles.length > 0 ? (
				<div
					aria-busy={isPlaceholderData}
					className={isPlaceholderData ? "opacity-60" : undefined}
				>
					<ul className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-6">
						{titles.map((media) => (
							<li key={media.id}>
								<TitleCard media={media} />
							</li>
						))}
					</ul>
					<LoadMore query={titlesQuery} />
				</div>
			) : (
				!error && (
					<p role="status" className="text-muted-foreground">
						{q
							? `No results for "${q}".`
							: hasActiveFilters
								? "No media matches the current filters."
								: emptyMessage}
					</p>
				)
			)}
		</div>
	);
}

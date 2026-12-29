import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertCircle, ChevronRight } from "lucide-react";
import { useEffect, useRef } from "react";
import type { components } from "@/api.gen";
import { readAgain, useAdminEvents } from "@/hooks/useAdminEventStream";
import { apiClient } from "@/lib/apiClient";
import { useCursorPages, useLeaveEmptiedPage } from "@/lib/cursorPages";
import { apiError } from "@/lib/problem";
import {
	ENRICHMENT_KEY,
	KIND_LABELS,
	matchSummary,
	STATUS_LABELS,
	titleKey,
	titleWithYear,
} from "./enrichment";
import { SourceFiles } from "./SourceFiles";
import { PAGE_SIZE, Pager } from "./shared";
import { TitleMetadata } from "./TitleMetadata";

type EnrichmentStatus = components["schemas"]["EnrichmentStatus"];

/** Which titles are listed: those of one enrichment status, or all of them. */
export type EnrichmentFilter = EnrichmentStatus | "all";

// The two an administrator has something to do about come first.
export const ENRICHMENT_FILTERS: readonly EnrichmentFilter[] = [
	"unmatched",
	"failed",
	"pending",
	"enriched",
	"all",
];

const LIST_KEY = [...ENRICHMENT_KEY, "list"] as const;

/** How often at most the list is read again while titles are being enriched:
 * a sweep sends an event for every title it tries. */
const LIST_REFRESH_MS = 2_000;

/** How many of a title's files its row names; its own page names them all. */
const LISTED_FILES = 5;

/** Titles by where their enrichment stands, or the one being corrected. */
export function MetadataTab({
	filter,
	mediaId,
	onFilter,
	onOpenTitle,
}: {
	filter: EnrichmentFilter;
	/** The title being corrected, if one is open. */
	mediaId: string | undefined;
	onFilter: (filter: EnrichmentFilter) => void;
	/** Open a title, or go back to the list with `undefined`. */
	onOpenTitle: (mediaId: string | undefined) => void;
}) {
	const queryClient = useQueryClient();
	const listRefresh = useRef<ReturnType<typeof setTimeout>>(undefined);
	useEffect(() => () => clearTimeout(listRefresh.current), []);

	useAdminEvents({
		enabled: true,
		onEvent: ({ enrichment }) => {
			if (!enrichment) return;
			readAgain(queryClient, titleKey(enrichment.media_id));
			listRefresh.current ??= setTimeout(() => {
				listRefresh.current = undefined;
				queryClient.invalidateQueries({ queryKey: LIST_KEY });
			}, LIST_REFRESH_MS);
		},
		onOpen: () => readAgain(queryClient, ENRICHMENT_KEY),
	});

	if (mediaId) {
		return (
			<TitleMetadata
				key={mediaId}
				mediaId={mediaId}
				onBack={() => onOpenTitle(undefined)}
			/>
		);
	}
	return (
		<div className="space-y-6">
			<div className="flex w-fit max-w-full flex-wrap overflow-hidden rounded-lg border border-border">
				{ENRICHMENT_FILTERS.map((value) => (
					<button
						key={value}
						type="button"
						aria-pressed={value === filter}
						onClick={() => onFilter(value)}
						className={`px-3 py-1.5 text-sm transition-colors ${
							value === filter
								? "bg-primary text-primary-foreground"
								: "bg-muted text-muted-foreground hover:bg-accent hover:text-foreground"
						}`}
					>
						{value === "all" ? "All" : STATUS_LABELS[value]}
					</button>
				))}
			</div>
			{/* Keyed, since a cursor belongs to the filter it was read under. */}
			<TitleList key={filter} filter={filter} onOpenTitle={onOpenTitle} />
		</div>
	);
}

function TitleList({
	filter,
	onOpenTitle,
}: {
	filter: EnrichmentFilter;
	onOpenTitle: (mediaId: string) => void;
}) {
	const pages = useCursorPages();
	const { data, isLoading, isFetching, error } = useQuery({
		queryKey: [...LIST_KEY, filter, pages.after ?? null],
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/admin/enrichment", {
				params: {
					query: {
						status: filter === "all" ? undefined : filter,
						first: PAGE_SIZE,
						after: pages.after,
					},
				},
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load titles");
			return data;
		},
	});

	const emptied = useLeaveEmptiedPage(pages, data, isFetching);
	const total = data?.total ?? 0;

	return (
		<section
			aria-label="Titles by enrichment"
			className="rounded-xl bg-card border border-border overflow-hidden"
		>
			<div className="px-6 py-4 border-b border-border flex items-center justify-between">
				<h2 className="text-lg font-semibold text-foreground">Titles</h2>
				<span className="text-sm text-muted-foreground">{total} total</span>
			</div>

			{error && (
				<div className="px-6 py-8 text-center">
					<AlertCircle className="mx-auto text-danger mb-3" size={32} />
					<p className="text-danger font-medium">{error.message}</p>
				</div>
			)}
			{(isLoading || emptied) && (
				<div className="px-6 py-12 text-center text-muted-foreground">
					Loading titles...
				</div>
			)}
			{data?.items.length === 0 && !emptied && (
				<div className="px-6 py-12 text-center text-muted-foreground">
					No titles have this status.
				</div>
			)}
			{data && data.items.length > 0 && (
				<ul className="divide-y divide-border">
					{data.items.map((title) => (
						<li key={title.media_id}>
							<button
								type="button"
								onClick={() => onOpenTitle(title.media_id)}
								className="w-full px-6 py-4 flex items-center gap-4 text-left hover:bg-accent transition-colors"
							>
								<span className="flex-1 min-w-0">
									<span className="block text-foreground font-medium truncate">
										{titleWithYear(title)}
									</span>
									<span className="block text-xs text-muted-foreground mt-0.5">
										{KIND_LABELS[title.kind]} · {STATUS_LABELS[title.status]}
										{matchSummary(title) && ` · ${matchSummary(title)}`}
									</span>
									<SourceFiles title={title} limit={LISTED_FILES} />
									{title.last_error && (
										<span className="block text-xs text-danger mt-0.5">
											{title.last_error}
										</span>
									)}
								</span>
								<ChevronRight
									size={16}
									className="text-muted-foreground shrink-0"
								/>
							</button>
						</li>
					))}
				</ul>
			)}
			<Pager
				pages={pages}
				totalPages={Math.max(1, Math.ceil(total / PAGE_SIZE))}
				endCursor={
					data?.page_info.has_next_page ? data.page_info.end_cursor : null
				}
				disabled={isLoading}
			/>
		</section>
	);
}

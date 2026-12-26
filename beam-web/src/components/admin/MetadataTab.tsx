import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertCircle, ChevronRight } from "lucide-react";
import { useEffect, useRef } from "react";
import type { components } from "@/api.gen";
import { readAgain, useAdminEvents } from "@/hooks/useAdminEventStream";
import { apiClient } from "@/lib/apiClient";
import { useCursorPages } from "@/lib/cursorPages";
import { apiError } from "@/lib/problem";
import {
	ENRICHMENT_KEY,
	KIND_LABELS,
	matchSummary,
	STATUS_LABELS,
	titleKey,
	titleWithYear,
} from "./enrichment";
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
			<div className="flex overflow-hidden rounded-lg border border-gray-700 w-fit">
				{ENRICHMENT_FILTERS.map((value) => (
					<button
						key={value}
						type="button"
						aria-pressed={value === filter}
						onClick={() => onFilter(value)}
						className={`px-3 py-1.5 text-sm transition-colors ${
							value === filter
								? "bg-cyan-600 text-white"
								: "bg-gray-800 text-gray-400 hover:bg-gray-700 hover:text-white"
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
	const { data, isLoading, error } = useQuery({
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

	const total = data?.total ?? 0;

	return (
		<section
			aria-label="Titles by enrichment"
			className="rounded-xl bg-gray-800/30 border border-gray-700/50 overflow-hidden"
		>
			<div className="px-6 py-4 border-b border-gray-700/50 flex items-center justify-between">
				<h2 className="text-lg font-semibold text-white">Titles</h2>
				<span className="text-sm text-gray-500">{total} total</span>
			</div>

			{error && (
				<div className="px-6 py-8 text-center">
					<AlertCircle className="mx-auto text-red-400 mb-3" size={32} />
					<p className="text-red-400 font-medium">{error.message}</p>
				</div>
			)}
			{isLoading && (
				<div className="px-6 py-12 text-center text-gray-500">
					Loading titles...
				</div>
			)}
			{data?.items.length === 0 && (
				<div className="px-6 py-12 text-center text-gray-500">
					No titles have this status.
				</div>
			)}
			{data && data.items.length > 0 && (
				<ul className="divide-y divide-gray-700/30">
					{data.items.map((title) => (
						<li key={title.media_id}>
							<button
								type="button"
								onClick={() => onOpenTitle(title.media_id)}
								className="w-full px-6 py-4 flex items-center gap-4 text-left hover:bg-gray-700/20 transition-colors"
							>
								<span className="flex-1 min-w-0">
									<span className="block text-gray-200 font-medium truncate">
										{titleWithYear(title)}
									</span>
									<span className="block text-xs text-gray-500 mt-0.5">
										{KIND_LABELS[title.kind]} · {STATUS_LABELS[title.status]}
										{matchSummary(title) && ` · ${matchSummary(title)}`}
									</span>
									{title.last_error && (
										<span className="block text-xs text-red-400 mt-0.5">
											{title.last_error}
										</span>
									)}
								</span>
								<ChevronRight size={16} className="text-gray-600 shrink-0" />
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

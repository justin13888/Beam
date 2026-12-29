import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { Button } from "@/components/ui/button";
import { apiClient } from "@/lib/apiClient";
import { useCursorPages, useLeaveEmptiedPage } from "@/lib/cursorPages";
import { apiError } from "@/lib/problem";
import { REPORT_REASONS } from "@/lib/titleReports";
import { KIND_LABELS, titleWithYear } from "./enrichment";
import { formatTimeAgo, LoadFailure, PAGE_SIZE, Pager } from "./shared";

type TitleReport = components["schemas"]["TitleReport"];

const REPORTS_KEY = ["admin", "reports"] as const;

/** What viewers reported wrong with titles, until an administrator closes it. */
export function ReportsTab() {
	const pages = useCursorPages();
	const { data, isLoading, isFetching, error, refetch } = useQuery({
		queryKey: [...REPORTS_KEY, pages.after ?? null],
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/admin/reports", {
				params: { query: { first: PAGE_SIZE, after: pages.after } },
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load reports");
			return data;
		},
	});

	const emptied = useLeaveEmptiedPage(pages, data, isFetching);

	if (error && !data) {
		return (
			<LoadFailure
				title="Failed to load reports"
				error={error}
				onRetry={refetch}
			/>
		);
	}

	const total = data?.total ?? 0;
	return (
		<section
			aria-label="Title reports"
			className="rounded-xl bg-card border border-border overflow-hidden"
		>
			<div className="px-6 py-4 border-b border-border flex items-center justify-between">
				<h2 className="text-lg font-semibold text-foreground">Title reports</h2>
				<span className="text-sm text-muted-foreground">{total} open</span>
			</div>
			{(isLoading || emptied) && (
				<div className="px-6 py-12 text-center text-muted-foreground">
					Loading reports...
				</div>
			)}
			{data?.items.length === 0 && !emptied && (
				<div className="px-6 py-12 text-center text-muted-foreground">
					No open reports.
				</div>
			)}
			{data && data.items.length > 0 && (
				<ul className="divide-y divide-border">
					{data.items.map((report) => (
						<ReportRow key={report.id} report={report} />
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

function ReportRow({ report }: { report: TitleReport }) {
	const queryClient = useQueryClient();
	const title = titleWithYear(report);
	const close = useMutation({
		mutationFn: async () => {
			const { error, response } = await apiClient.DELETE(
				"/v1/admin/reports/{id}",
				{ params: { path: { id: report.id } }, credentials: "include" },
			);
			if (error || !response.ok) throw apiError(error, "Try again shortly");
		},
		onError: (err) =>
			toast.error(`The report could not be closed: ${err.message}`),
		// After a failure too: another administrator may have closed it.
		onSettled: () => queryClient.invalidateQueries({ queryKey: REPORTS_KEY }),
	});

	return (
		<li className="px-6 py-4 flex flex-wrap items-center gap-4">
			<div className="flex-1 min-w-0">
				<Link
					to="/admin"
					search={{ tab: "metadata", media: report.media_id }}
					className="font-medium text-foreground hover:text-link hover:underline"
				>
					{title}
				</Link>
				<p className="text-sm text-foreground mt-0.5">
					{REPORT_REASONS[report.reason]}
				</p>
				{report.note && (
					<p className="text-sm text-muted-foreground mt-0.5 whitespace-pre-line break-words">
						{report.note}
					</p>
				)}
				<p className="text-xs text-muted-foreground mt-1">
					{KIND_LABELS[report.kind]} · {report.user_name ?? "Deleted user"} ·{" "}
					{formatTimeAgo(report.reported_at)}
				</p>
			</div>
			<Button
				variant="outline"
				size="sm"
				onClick={() => close.mutate()}
				disabled={close.isPending}
				aria-label={`Close report of ${title}`}
				className="border-border text-foreground hover:bg-accent"
			>
				Close
			</Button>
		</li>
	);
}

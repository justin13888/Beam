import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { MonitorPlay } from "lucide-react";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { Button } from "@/components/ui/button";
import { useFailureToast } from "@/hooks/failureToast";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";
import {
	cardClass,
	formatTimeAgo,
	formatTimestamp,
	HEIGHT_LABELS,
	LoadFailure,
	RefreshButton,
	StaleNotice,
} from "./shared";

type AdminStream = components["schemas"]["AdminStream"];

const QUERY_KEY = ["admin", "streams"];

/** The list has no live updates, so it is read again this often. */
const REFRESH_MS = 10_000;

/** Whose stream it is. An account can be deleted while one runs. */
function owner({ user_name }: AdminStream): string {
	return user_name ?? "a deleted account";
}

/** What is being sent, never which title. */
function describe({ kind, version }: AdminStream): string {
	const parts = [kind === "download" ? "Download" : "Playback"];
	if (version && version.height_class !== "unknown")
		parts.push(HEIGHT_LABELS[version.height_class]);
	if (version && version.container !== "unknown") parts.push(version.container);
	return parts.join(" · ");
}

/** What is playing and downloading now, and a way to stop each. */
export function StreamsTab() {
	const queryClient = useQueryClient();
	const reportFailure = useFailureToast();
	const { data, error, isLoading, isFetching, refetch, dataUpdatedAt } =
		useQuery({
			queryKey: QUERY_KEY,
			queryFn: async () => {
				const { data, error } = await apiClient.GET("/v1/admin/streams", {
					credentials: "include",
				});
				if (error) throw apiError(error, "Failed to load streams");
				return data;
			},
			refetchInterval: REFRESH_MS,
		});

	const stop = useMutation({
		mutationFn: async ({ id }: AdminStream) => {
			const { error, response } = await apiClient.DELETE(
				"/v1/admin/streams/{id}",
				{ params: { path: { id } }, credentials: "include" },
			);
			// Gone already is what was asked for.
			if (response.status === 404) return;
			if (error || !response.ok) throw apiError(error, "Failed to stop it");
		},
		onSuccess: (_, stream) =>
			toast.success(`Stopped what ${owner(stream)} was playing`),
		onError: (err, stream) =>
			reportFailure(`Failed to stop ${owner(stream)}`, err),
		onSettled: () => queryClient.invalidateQueries({ queryKey: QUERY_KEY }),
	});

	if (isLoading) {
		return <p className="text-muted-foreground">Loading streams...</p>;
	}
	if (!data) {
		return (
			<LoadFailure
				title="Failed to load streams"
				error={error ?? new Error("Failed to load streams")}
				onRetry={refetch}
			/>
		);
	}
	return (
		<div className="space-y-4">
			<div className="flex items-center justify-between gap-3">
				<div>
					<h2 className="text-lg font-semibold text-foreground">
						Active streams
					</h2>
					<p className="text-sm text-muted-foreground">
						What is playing or downloading now. Titles are never shown.
					</p>
				</div>
				<RefreshButton onClick={refetch} isFetching={isFetching} />
			</div>
			{error && <StaleNotice error={error} updatedAt={dataUpdatedAt} />}
			{data.items.length === 0 ? (
				<div className={`${cardClass} text-center`}>
					<MonitorPlay
						className="mx-auto text-muted-foreground mb-3"
						size={32}
					/>
					<p className="text-muted-foreground">Nothing is playing.</p>
				</div>
			) : (
				<ul className="space-y-3" aria-label="Active streams">
					{data.items.map((stream) => (
						<li
							key={stream.id}
							className={`${cardClass} flex flex-wrap items-center justify-between gap-3`}
						>
							<div className="min-w-0">
								<p className="font-medium text-foreground truncate">
									{owner(stream)}
								</p>
								<p className="text-sm text-muted-foreground">
									{stream.device} · {stream.address}
								</p>
								<p className="text-xs text-muted-foreground mt-1">
									{describe(stream)} ·{" "}
									<span title={formatTimestamp(stream.started_at)}>
										Started {formatTimeAgo(stream.started_at)}
									</span>
								</p>
							</div>
							<Button
								variant="outline"
								size="sm"
								aria-label={`Stop ${owner(stream)} on ${stream.device}`}
								disabled={stop.isPending}
								onClick={() => stop.mutate(stream)}
								className="border-border text-danger hover:bg-danger/10 hover:text-danger hover:border-danger/40"
							>
								Stop
							</Button>
						</li>
					))}
				</ul>
			)}
		</div>
	);
}

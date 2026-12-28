import { useQuery } from "@tanstack/react-query";
import { CheckCircle2, ExternalLink } from "lucide-react";
import type { components } from "@/api.gen";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";
import { cardClass, LoadFailure, RefreshButton, StaleNotice } from "./shared";

type AdminProblem = components["schemas"]["AdminProblem"];

const TITLES: Record<AdminProblem["code"], string> = {
	cookies_not_secure: "Session cookies are not secure",
	proxy_not_trusted: "A proxy is not trusted",
	no_admin_claim: "Nobody can become an administrator",
	metrics_exposed: "Metrics can be read from outside",
	library_missing: "A library's folder is missing",
	library_writable: "A library's folder is writable",
	metadata_provider_unavailable: "A metadata provider is not working",
	metadata_failing: "Metadata lookups are failing",
	preview_space_low: "Too little space for previews",
	newer_release: "A newer release is out",
};

const SEVERITIES: Record<
	AdminProblem["severity"],
	{ label: string; className: string }
> = {
	critical: {
		label: "Critical",
		className: "bg-danger/10 text-danger border-danger/40",
	},
	caution: {
		label: "Caution",
		className: "bg-warning/10 text-warning border-warning/40",
	},
	notice: {
		label: "Notice",
		className: "bg-link/10 text-link border-link/40",
	},
};

/** What is insecure or broken on this server now, and how to fix it. */
export function ProblemsTab() {
	const { data, error, isLoading, isFetching, refetch, dataUpdatedAt } =
		useQuery({
			queryKey: ["admin", "problems"],
			queryFn: async () => {
				const { data, error } = await apiClient.GET("/v1/admin/problems", {
					credentials: "include",
				});
				if (error) throw apiError(error, "Failed to load problems");
				return data;
			},
		});

	if (isLoading) {
		return <p className="text-muted-foreground">Looking for problems...</p>;
	}
	if (!data) {
		return (
			<LoadFailure
				title="Failed to load problems"
				error={error ?? new Error("Failed to load problems")}
				onRetry={refetch}
			/>
		);
	}
	return (
		<div className="space-y-4">
			<div className="flex items-center justify-between gap-3">
				<div>
					<h2 className="text-lg font-semibold text-foreground">Problems</h2>
					<p className="text-sm text-muted-foreground">
						What is insecure or broken now. Each goes away once it is fixed.
					</p>
				</div>
				<RefreshButton onClick={refetch} isFetching={isFetching} />
			</div>
			{error && <StaleNotice error={error} updatedAt={dataUpdatedAt} />}
			{data.items.length === 0 ? (
				<div className={`${cardClass} text-center`}>
					<CheckCircle2 className="mx-auto text-success mb-3" size={32} />
					<p className="text-muted-foreground">No problems found.</p>
				</div>
			) : (
				<ul className="space-y-3" aria-label="Problems">
					{data.items.map((problem) => {
						const { code, subject, explanation, help_url } = problem;
						const severity = SEVERITIES[problem.severity];
						return (
							<li key={`${code}/${subject}`} className={cardClass}>
								<div className="flex flex-wrap items-center gap-2">
									<span
										className={`px-2 py-0.5 rounded text-xs font-medium border ${severity.className}`}
									>
										{severity.label}
									</span>
									<h3 className="font-medium text-foreground">
										{TITLES[code]}
										{subject && `: ${subject}`}
									</h3>
								</div>
								<p className="mt-2 text-sm text-muted-foreground">
									{explanation}
								</p>
								<a
									href={help_url}
									target="_blank"
									rel="noreferrer"
									aria-label={`How to fix: ${TITLES[code]}`}
									className="mt-2 inline-flex items-center gap-1.5 text-sm text-link hover:underline"
								>
									How to fix
									<ExternalLink size={13} aria-hidden />
								</a>
							</li>
						);
					})}
				</ul>
			)}
		</div>
	);
}

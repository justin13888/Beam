import { useQuery } from "@tanstack/react-query";
import type { components } from "@/api.gen";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";
import {
	cardClass,
	formatTimestamp,
	LoadFailure,
	RefreshButton,
	StaleNotice,
} from "./shared";

type Schemas = components["schemas"];
type LibraryReport = Schemas["LibraryReport"];

const COUNT_LABELS: Record<Schemas["LibraryCountBucket"], string> = {
	none: "None",
	from_1_to_9: "1 to 9",
	from_10_to_99: "10 to 99",
	from_100_to_999: "100 to 999",
	from_1000_to_9999: "1,000 to 9,999",
	at_least_10000: "10,000 or more",
};

const FILE_SIZE_LABELS: Record<Schemas["LibraryFileSizeBucket"], string> = {
	under_1_gib: "Under 1 GiB",
	from_1_to_4_gib: "1 to 4 GiB",
	from_4_to_10_gib: "4 to 10 GiB",
	from_10_to_25_gib: "10 to 25 GiB",
	from_25_to_50_gib: "25 to 50 GiB",
	at_least_50_gib: "50 GiB or more",
};

const TOTAL_SIZE_LABELS: Record<Schemas["LibraryTotalSizeBucket"], string> = {
	under_100_gib: "Under 100 GiB",
	from_100_gib_to_1_tib: "100 GiB to 1 TiB",
	from_1_to_10_tib: "1 to 10 TiB",
	from_10_to_50_tib: "10 to 50 TiB",
	at_least_50_tib: "50 TiB or more",
};

/** The report in a person's words, a section of name and range at a time. */
function sections(report: LibraryReport): [string, [string, string][]][] {
	const named = (counts: Schemas["LibraryReportCount"][]) =>
		counts.map(({ name, count }): [string, string] => [
			name,
			COUNT_LABELS[count],
		]);
	return [
		[
			"Library",
			[
				["Libraries", COUNT_LABELS[report.libraries]],
				["Movies", COUNT_LABELS[report.titles.movies]],
				["Shows", COUNT_LABELS[report.titles.shows]],
				["Seasons", COUNT_LABELS[report.seasons]],
				["Episodes", COUNT_LABELS[report.episodes]],
				["Movie files", COUNT_LABELS[report.files.movie]],
				["Episode files", COUNT_LABELS[report.files.episode]],
				["Unclassified files", COUNT_LABELS[report.files.unclassified]],
				["Total size", TOTAL_SIZE_LABELS[report.total_size]],
			],
		],
		[
			"File sizes",
			report.file_sizes.map(({ bucket, count }) => [
				FILE_SIZE_LABELS[bucket],
				COUNT_LABELS[count],
			]),
		],
		["Containers", named(report.containers)],
		["Video codecs", named(report.codecs.video)],
		["Audio codecs", named(report.codecs.audio)],
		["Subtitle codecs", named(report.codecs.subtitle)],
	];
}

/** The anonymous library report this server would send, for an operator
 * deciding whether to opt in. Reading it sends nothing (ADR-0019). */
export function LibraryReportTab() {
	const { data, error, refetch, isFetching, dataUpdatedAt } = useQuery({
		queryKey: ["admin", "telemetry", "library"],
		queryFn: async () => {
			const { data, error } = await apiClient.GET(
				"/v1/admin/telemetry/library",
				{ credentials: "include" },
			);
			if (error) throw apiError(error, "Failed to load the library report");
			return data;
		},
	});

	if (!data) {
		return error ? (
			<LoadFailure
				title="Failed to load the library report"
				error={error}
				onRetry={refetch}
			/>
		) : (
			<div className="px-6 py-12 text-center text-muted-foreground">
				Loading the library report...
			</div>
		);
	}

	const { report } = data;
	return (
		<div className="space-y-8">
			<div className="flex items-start justify-between gap-4">
				<div className="text-sm text-muted-foreground space-y-1">
					<p className="text-foreground">
						{data.destination_configured ? (
							`Sending to ${data.destination_origin ?? "the configured collector"}.`
						) : (
							<>
								Not sending. Set{" "}
								<code className="text-foreground">BEAM_TELEMETRY_URL</code> on
								the server to opt in; this is what it would send.
							</>
						)}
					</p>
					{data.last_sent_at && (
						<p>Last sent {formatTimestamp(data.last_sent_at)}.</p>
					)}
					{data.next_send_at && (
						<p>Next due {formatTimestamp(data.next_send_at)}.</p>
					)}
					<p>Every number is a range; no title, path or account is included.</p>
				</div>
				<RefreshButton onClick={refetch} isFetching={isFetching} />
			</div>
			{error && <StaleNotice error={error} updatedAt={dataUpdatedAt} />}

			<p className="text-sm text-muted-foreground">
				Report for {report.generated_on} · server v{report.server_version} ·
				format {report.schema_version}
			</p>
			<div className="grid grid-cols-1 lg:grid-cols-2 gap-6">
				{sections(report).map(([heading, rows]) => (
					<section key={heading} aria-label={heading} className={cardClass}>
						<h2 className="text-lg font-semibold text-foreground mb-3">
							{heading}
						</h2>
						{rows.length === 0 ? (
							<p className="text-sm text-muted-foreground">None.</p>
						) : (
							<dl className="space-y-1.5 text-sm">
								{rows.map(([name, range]) => (
									<div key={name} className="flex justify-between gap-4">
										<dt className="text-muted-foreground">{name}</dt>
										<dd className="text-foreground">{range}</dd>
									</div>
								))}
							</dl>
						)}
					</section>
				))}
			</div>

			<section aria-label="Payload" className={cardClass}>
				<h2 className="text-lg font-semibold text-foreground mb-3">
					Exactly what is sent ({data.content_type})
				</h2>
				{/* The request body as the server encoded it: not reformatted. */}
				<pre className="max-h-96 overflow-y-auto whitespace-pre-wrap break-all rounded bg-card p-3 text-xs text-muted-foreground">
					{data.payload}
				</pre>
			</section>
		</div>
	);
}

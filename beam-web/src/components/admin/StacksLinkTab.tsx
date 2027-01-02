import { useQuery } from "@tanstack/react-query";
import type { ReactNode } from "react";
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

type StacksServer = components["schemas"]["StacksServer"];

const HELP_URL = "https://beam.justinchung.net/operate/stacks/";

const STATES: Record<
	StacksServer["state"],
	{ label: string; className: string }
> = {
	unchecked: {
		label: "Not checked yet",
		className: "bg-link/10 text-link border-link/40",
	},
	reachable: {
		label: "Connected",
		className: "bg-success/10 text-success border-success/40",
	},
	unreachable: {
		label: "Not connected",
		className: "bg-danger/10 text-danger border-danger/40",
	},
};

/** "2 seconds ahead", as an administrator would say it. */
function clockDifference(secs: number): string {
	if (secs === 0) return "None";
	const size = Math.abs(secs);
	return `${size} ${size === 1 ? "second" : "seconds"} ${secs > 0 ? "ahead" : "behind"}`;
}

function Row({ label, children }: { label: string; children: ReactNode }) {
	return (
		<div className="py-2 sm:grid sm:grid-cols-3 sm:gap-4">
			<dt className="text-sm text-muted-foreground">{label}</dt>
			<dd className="text-sm text-foreground break-all sm:col-span-2">
				{children}
			</dd>
		</div>
	);
}

function Server({ server }: { server: StacksServer }) {
	const {
		own_fingerprint,
		fingerprint,
		url,
		server_url,
		checked_at,
		last_contact_at,
		clock_difference_secs,
		clock_tolerance_secs,
		last_failure,
	} = server;
	const state = STATES[server.state];
	const clocksApart =
		clock_difference_secs != null &&
		Math.abs(clock_difference_secs) > clock_tolerance_secs;

	return (
		<div className={`${cardClass} space-y-4`}>
			<div className="flex flex-wrap items-center gap-2">
				<h3 className="font-medium text-foreground">{url}</h3>
				<span
					className={`px-2 py-0.5 rounded text-xs font-medium border ${state.className}`}
				>
					{state.label}
				</span>
			</div>
			{server.state === "unreachable" && last_failure && (
				<p role="alert" className="text-sm text-danger break-words">
					{last_failure.reason}
				</p>
			)}
			{clocksApart && (
				<p role="alert" className="text-sm text-warning">
					The two servers' clocks are more than {clock_tolerance_secs} seconds
					apart, so each refuses the other's requests. Turn on time
					synchronization on both.
				</p>
			)}
			<dl className="divide-y divide-border">
				<Row label="Beam's fingerprint, for the Stacks administrator">
					<code>{own_fingerprint}</code>
				</Row>
				<Row label="Stacks' fingerprint">
					<code>{fingerprint}</code>
				</Row>
				{server_url !== url && <Row label="Beam calls it at">{server_url}</Row>}
				<Row label="Last checked">
					{checked_at ? formatTimestamp(checked_at) : "Not yet"}
				</Row>
				<Row label="Last contact">
					{last_contact_at
						? formatTimestamp(last_contact_at)
						: "None since Beam started"}
				</Row>
				<Row label="Stacks' clock, compared with Beam's">
					{clock_difference_secs == null
						? "Not known yet"
						: clockDifference(clock_difference_secs)}
				</Row>
				{last_failure && server.state !== "unreachable" && (
					<Row label="Last problem">
						{formatTimestamp(last_failure.failed_at)}: {last_failure.reason}
					</Row>
				)}
			</dl>
		</div>
	);
}

/** The Stacks server this one is connected to, and how it is doing. */
export function StacksLinkTab() {
	const { data, error, isLoading, isFetching, refetch, dataUpdatedAt } =
		useQuery({
			queryKey: ["admin", "stacks"],
			queryFn: async () => {
				const { data, error } = await apiClient.GET("/v1/admin/stacks", {
					credentials: "include",
				});
				if (error) throw apiError(error, "Failed to load the Stacks server");
				return data;
			},
		});

	if (isLoading) {
		return <p className="text-muted-foreground">Loading...</p>;
	}
	if (!data) {
		return (
			<LoadFailure
				title="Failed to load the Stacks server"
				error={error ?? new Error("Failed to load the Stacks server")}
				onRetry={refetch}
			/>
		);
	}
	return (
		<div className="space-y-4">
			<div className="flex items-center justify-between gap-3">
				<div>
					<h2 className="text-lg font-semibold text-foreground">Stacks</h2>
					<p className="text-sm text-muted-foreground">
						The Stacks server Beam is connected to. Beam checks it every minute.
					</p>
				</div>
				<RefreshButton onClick={refetch} isFetching={isFetching} />
			</div>
			{error && <StaleNotice error={error} updatedAt={dataUpdatedAt} />}
			{data.server ? (
				<Server server={data.server} />
			) : (
				<div className={`${cardClass} text-center`}>
					<p className="text-muted-foreground">
						No Stacks server is connected.{" "}
						<a
							href={HELP_URL}
							target="_blank"
							rel="noreferrer"
							className="text-link hover:underline"
						>
							How to connect one
						</a>
					</p>
				</div>
			)}
		</div>
	);
}

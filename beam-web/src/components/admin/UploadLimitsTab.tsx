import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useId, useState } from "react";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useFailureToast } from "@/hooks/failureToast";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";
import { cardClass, LoadFailure, StaleNotice } from "./shared";

type Settings = components["schemas"]["UploadLimitSettings"];
type Limit = keyof Settings;

const QUERY_KEY = ["admin", "upload-limits"];

const LIMITS: readonly {
	limit: Limit;
	label: string;
	/** How a sentence names it. */
	name: string;
	help: string;
}[] = [
	{
		limit: "server_kbps",
		label: "Whole server (Mbit/s)",
		name: "whole-server limit",
		help: "Every stream and download together.",
	},
	{
		limit: "per_user_kbps",
		label: "Each user (Mbit/s)",
		name: "per-user limit",
		help: "One person's streams and downloads together. A video whose bitrate is higher does not play without stopping.",
	},
];

/** The bounds are the server's: `UploadLimitKbps` in the API description. Not
 * grouped, because a field refuses "100,000". */
const REFUSED = "Enter 0.5 to 100000, or leave it blank for no limit.";

/** `kbps` in megabits per second, as the fields take it: `7500` is `7.5`. */
function toMbps(kbps: number | null): string {
	return kbps === null ? "" : String(kbps / 1000);
}

/** What a field asks for: `null` for no limit, `undefined` for no number. */
function toKbps(typed: string): number | null | undefined {
	const text = typed.trim();
	if (text === "") return null;
	if (!/^(\d+\.?\d*|\.\d+)$/.test(text)) return undefined;
	const kbps = Math.round(Number(text) * 1000);
	// Past this JSON has no exact number, and past the largest double it would
	// say `null`: no limit.
	return Number.isSafeInteger(kbps) ? kbps : undefined;
}

/** A refusal of the limits it names, by the problem's JSON pointers. */
class LimitsRefused extends Error {
	constructor(readonly limits: readonly Limit[]) {
		super(REFUSED);
	}
}

/** The limits a refused request's problem document names. */
function namedLimits(error: unknown): Limit[] {
	const errors = (error as { errors?: unknown } | undefined)?.errors;
	if (!Array.isArray(errors)) return [];
	return LIMITS.map(({ limit }) => limit).filter((limit) =>
		errors.some((entry) => entry?.pointer === `/${limit}`),
	);
}

async function putLimits(body: Settings): Promise<Settings> {
	const { data, error, response } = await apiClient.PUT(
		"/v1/admin/upload-limits",
		{ body, credentials: "include" },
	);
	if (data) return data;
	const refused = response.status === 422 ? namedLimits(error) : [];
	if (refused.length > 0) throw new LimitsRefused(refused);
	throw apiError(error, "Failed to save the upload limits");
}

async function deleteLimits(): Promise<Settings> {
	const { data, error } = await apiClient.DELETE("/v1/admin/upload-limits", {
		credentials: "include",
	});
	if (error) throw apiError(error, "Failed to reset the upload limits");
	return data;
}

/** One change to the limits, and what to say of it. */
interface Change {
	send: () => Promise<Settings>;
	/** The fields it settles, whose typed text it replaces. */
	settles: readonly Limit[];
	done: string;
	failed: string;
}

/** How fast files may leave the server, and ways to change that. */
export function UploadLimitsTab() {
	const { data, error, isLoading, refetch, dataUpdatedAt } = useQuery({
		queryKey: QUERY_KEY,
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/admin/upload-limits", {
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load the upload limits");
			return data;
		},
	});

	if (isLoading) {
		return <p className="text-muted-foreground">Loading upload limits...</p>;
	}
	if (!data) {
		return (
			<LoadFailure
				title="Failed to load the upload limits"
				error={error ?? new Error("Failed to load the upload limits")}
				onRetry={refetch}
			/>
		);
	}
	return (
		<div className="space-y-4">
			<div>
				<h2 className="text-lg font-semibold text-foreground">Upload limits</h2>
				<p className="text-sm text-muted-foreground">
					How fast streams and downloads may leave the server. Networks the
					server's configuration exempts are not limited. A change reaches
					running streams at once.
				</p>
			</div>
			{error && <StaleNotice error={error} updatedAt={dataUpdatedAt} />}
			<LimitsForm inForce={data} />
		</div>
	);
}

function LimitsForm({ inForce }: { inForce: Settings }) {
	const id = useId();
	const queryClient = useQueryClient();
	const reportFailure = useFailureToast();
	// Only what was typed: a field nobody touched follows the server.
	const [typed, setTyped] = useState<Partial<Record<Limit, string>>>({});
	const [refused, setRefused] = useState<readonly Limit[]>([]);

	const change = useMutation({
		mutationFn: async ({ send }: Change) => {
			// A read answered after this change would show the limits from before it.
			await queryClient.cancelQueries({ queryKey: QUERY_KEY });
			return send();
		},
		onSuccess: (now, { settles, done }) => {
			queryClient.setQueryData(QUERY_KEY, now);
			setTyped((was) => {
				const left = { ...was };
				for (const limit of settles) delete left[limit];
				return left;
			});
			setRefused((was) => was.filter((limit) => !settles.includes(limit)));
			toast.success(done);
		},
		onError: (err, { failed }) => {
			if (err instanceof LimitsRefused) setRefused(err.limits);
			else reportFailure(failed, err);
		},
	});

	const save = (event: FormEvent) => {
		event.preventDefault();
		const asked = (limit: Limit) => {
			const text = typed[limit];
			return text === undefined ? inForce[limit] : toKbps(text);
		};
		const server_kbps = asked("server_kbps");
		const per_user_kbps = asked("per_user_kbps");
		if (server_kbps === undefined || per_user_kbps === undefined) {
			setRefused(
				LIMITS.map(({ limit }) => limit).filter(
					(limit) => asked(limit) === undefined,
				),
			);
			return;
		}
		setRefused([]);
		change.mutate({
			send: () => putLimits({ server_kbps, per_user_kbps }),
			settles: ["server_kbps", "per_user_kbps"],
			done: "Upload limits saved",
			failed: "The upload limits could not be saved",
		});
	};

	return (
		<form onSubmit={save} className={`${cardClass} space-y-6`}>
			{LIMITS.map(({ limit, label, name, help }) => {
				const kbps = inForce[limit];
				const isRefused = refused.includes(limit);
				const fieldId = `${id}-${limit}`;
				return (
					<div key={limit} className="space-y-2">
						<Label htmlFor={fieldId} className="text-foreground">
							{label}
						</Label>
						<div className="flex flex-wrap items-center gap-3">
							<Input
								id={fieldId}
								inputMode="decimal"
								autoComplete="off"
								value={typed[limit] ?? toMbps(kbps)}
								placeholder="No limit"
								disabled={change.isPending}
								aria-invalid={isRefused}
								aria-describedby={
									isRefused
										? `${fieldId}-refused ${fieldId}-help`
										: `${fieldId}-help`
								}
								onChange={({ target }) => {
									setTyped((was) => ({ ...was, [limit]: target.value }));
									setRefused((was) => was.filter((other) => other !== limit));
								}}
								className="w-40 border-border bg-background text-foreground"
							/>
							{kbps !== null && (
								<Button
									type="button"
									variant="outline"
									size="sm"
									aria-label={`Remove the ${name}`}
									disabled={change.isPending}
									onClick={() =>
										change.mutate({
											send: () => putLimits({ ...inForce, [limit]: null }),
											settles: [limit],
											done: `Removed the ${name}`,
											failed: `The ${name} could not be removed`,
										})
									}
									className="border-border text-foreground hover:bg-accent"
								>
									Remove
								</Button>
							)}
						</div>
						{isRefused && (
							<p
								id={`${fieldId}-refused`}
								role="alert"
								className="text-sm text-danger"
							>
								{REFUSED}
							</p>
						)}
						<p id={`${fieldId}-help`} className="text-xs text-muted-foreground">
							In force: {kbps === null ? "no limit" : `${toMbps(kbps)} Mbit/s`}.{" "}
							{help}
						</p>
					</div>
				);
			})}
			<div className="flex flex-wrap items-center gap-3">
				<Button
					type="submit"
					disabled={change.isPending || Object.keys(typed).length === 0}
				>
					Save limits
				</Button>
				<Button
					type="button"
					variant="outline"
					disabled={change.isPending}
					onClick={() =>
						change.mutate({
							send: deleteLimits,
							settles: ["server_kbps", "per_user_kbps"],
							done: "The configured upload limits are in force",
							failed: "The upload limits could not be reset",
						})
					}
					className="border-border text-foreground hover:bg-accent"
				>
					Use the configured limits
				</Button>
			</div>
			<p className="text-xs text-muted-foreground">
				Limits saved here replace the ones in the server's configuration, across
				restarts too, until you return to those.
			</p>
		</form>
	);
}

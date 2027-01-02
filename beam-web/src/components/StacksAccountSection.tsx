import { queryOptions, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { Button } from "@/components/ui/button";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";

type StacksAccountStatus = components["schemas"]["StacksAccountStatus"];
type LinkedStacksAccount = components["schemas"]["LinkedStacksAccount"];

/** How often to look whether Stacks has answered a pending link. */
const PENDING_POLL_MS = 5_000;

/** The signed-in user's link with Stacks, watched while it is pending. */
export const stacksAccountQuery = queryOptions({
	queryKey: ["stacks-account"],
	queryFn: async (): Promise<StacksAccountStatus> => {
		const { data, error } = await apiClient.GET("/v1/me/stacks", {
			credentials: "include",
		});
		if (error) throw apiError(error, "Failed to load your Stacks account");
		return data;
	},
	refetchInterval: ({ state }) => {
		const link = state.data?.link;
		return link && !link.linked_at ? PENDING_POLL_MS : false;
	},
});

function LinkedAccount({
	link,
	replaces,
	isBusy,
	onDisconnect,
}: {
	link: LinkedStacksAccount;
	replaces: LinkedStacksAccount | null | undefined;
	isBusy: boolean;
	onDisconnect: () => void;
}) {
	const { account_name, linked_at } = link;
	return (
		<div className="flex flex-col gap-3 rounded-lg bg-card border border-border p-4 sm:flex-row sm:items-center sm:justify-between">
			<div className="min-w-0 space-y-1">
				<p className="font-medium text-foreground break-words">
					{account_name}
				</p>
				<p className="text-xs text-muted-foreground">
					{linked_at
						? `Connected since ${new Date(linked_at).toLocaleDateString(undefined, { dateStyle: "medium" })}`
						: "Waiting for Stacks to confirm the connection"}
				</p>
				{replaces && (
					<p className="text-xs text-muted-foreground break-words">
						Until then, {replaces.account_name} stays connected
					</p>
				)}
			</div>
			<Button
				variant="outline"
				onClick={onDisconnect}
				disabled={isBusy}
				className="shrink-0"
			>
				{linked_at || replaces ? "Disconnect" : "Cancel"}
			</Button>
		</div>
	);
}

/**
 * The profile's section on the user's Stacks account: connect one, see it, and
 * disconnect it. Nothing when this server is connected to no Stacks server.
 */
export function StacksAccountSection() {
	const queryClient = useQueryClient();
	const { data, error, refetch } = useQuery(stacksAccountQuery);
	const [isBusy, setIsBusy] = useState(false);

	const connect = async () => {
		setIsBusy(true);
		try {
			const { data, error } = await apiClient.POST("/v1/me/stacks/pairing", {
				credentials: "include",
			});
			if (error) throw apiError(error, "The server did not answer");
			window.location.assign(data.approval_url);
		} catch (err) {
			toast.error(
				`Failed to connect Stacks: ${err instanceof Error ? err.message : "unknown error"}`,
			);
		} finally {
			setIsBusy(false);
		}
	};

	const disconnect = async () => {
		if (
			(data?.link?.linked_at || data?.replaces) &&
			!confirm(
				"Disconnect Stacks? The two accounts stop sharing anything at once.",
			)
		) {
			return;
		}
		setIsBusy(true);
		try {
			const { error, response } = await apiClient.DELETE("/v1/me/stacks/link", {
				credentials: "include",
			});
			if (error || !response.ok)
				throw apiError(error, "The server did not answer");
			await queryClient.invalidateQueries(stacksAccountQuery);
		} catch (err) {
			toast.error(
				`Failed to disconnect Stacks: ${err instanceof Error ? err.message : "unknown error"}`,
			);
		} finally {
			setIsBusy(false);
		}
	};

	if (!data && !error) return null;
	if (data && data.server_url === null) return null;
	return (
		<section
			aria-labelledby="stacks-account"
			className="mt-8 rounded-xl bg-muted p-8 shadow-2xl border border-border"
		>
			<h2
				id="stacks-account"
				className="mb-2 text-xl font-bold text-foreground"
			>
				Stacks
			</h2>
			{data ? (
				<>
					<p className="mb-6 text-sm text-muted-foreground">
						Your account on <span className="break-all">{data.server_url}</span>
						.
					</p>
					{data.link ? (
						<LinkedAccount
							link={data.link}
							replaces={data.replaces}
							isBusy={isBusy}
							onDisconnect={disconnect}
						/>
					) : (
						<Button onClick={connect} disabled={isBusy}>
							Connect Stacks
						</Button>
					)}
				</>
			) : (
				<div className="space-y-4">
					<p className="text-danger">Error: {error?.message}</p>
					<Button onClick={() => refetch()} variant="outline">
						Retry
					</Button>
				</div>
			)}
		</section>
	);
}

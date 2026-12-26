import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
	AlertCircle,
	Ban,
	CheckCircle2,
	Shield,
	Users as UsersIcon,
} from "lucide-react";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { Button } from "@/components/ui/button";
import { useAuth } from "@/hooks/auth";
import { apiClient } from "@/lib/apiClient";
import { useCursorPages } from "@/lib/cursorPages";
import { apiError } from "@/lib/problem";
import { formatDate, PAGE_SIZE, Pager } from "./shared";

type AdminUser = components["schemas"]["AdminUser"];

export function UsersTab() {
	const { user: currentUser } = useAuth();
	const queryClient = useQueryClient();
	const pages = useCursorPages();

	const {
		data,
		isLoading: loading,
		error,
	} = useQuery({
		queryKey: ["admin", "users", pages.after ?? null],
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/admin/users", {
				params: { query: { first: PAGE_SIZE, after: pages.after } },
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load users");
			return data;
		},
	});

	const toggleDisabledMutation = useMutation({
		mutationFn: async (vars: { id: string; disabled: boolean }) => {
			const { error, response } = await apiClient.PATCH(
				"/v1/admin/users/{id}",
				{
					params: { path: { id: vars.id } },
					body: { disabled: vars.disabled },
					credentials: "include",
				},
			);
			if (error || !response.ok) throw apiError(error, "Failed to update user");
		},
	});

	const handleToggle = async (target: AdminUser) => {
		const nextDisabled = !target.disabled;
		if (
			nextDisabled &&
			!confirm(
				`Disable "${target.display_name}"? This immediately revokes their active sessions and blocks future logins.`,
			)
		) {
			return;
		}
		try {
			await toggleDisabledMutation.mutateAsync({
				id: target.id,
				disabled: nextDisabled,
			});
			queryClient.invalidateQueries({ queryKey: ["admin", "users"] });
			toast.success(
				nextDisabled
					? `Disabled "${target.display_name}"`
					: `Enabled "${target.display_name}"`,
			);
		} catch (err) {
			toast.error(
				`Failed to update "${target.display_name}": ${
					err instanceof Error ? err.message : "unknown error"
				}`,
			);
		}
	};

	const users = data?.items ?? [];
	const total = data?.total ?? 0;
	const totalPages = Math.max(1, Math.ceil(total / PAGE_SIZE));
	const endCursor = data?.page_info.has_next_page
		? data.page_info.end_cursor
		: null;

	return (
		<div className="rounded-xl bg-card border border-border overflow-hidden">
			<div className="px-6 py-4 border-b border-border flex items-center justify-between">
				<h2 className="text-lg font-semibold text-foreground">Users</h2>
				<span className="text-sm text-muted-foreground">{total} total</span>
			</div>

			{error && (
				<div className="px-6 py-8 text-center">
					<AlertCircle className="mx-auto text-danger mb-3" size={32} />
					<p className="text-danger font-medium">Failed to load users</p>
					<p className="text-muted-foreground text-sm mt-1">{error.message}</p>
				</div>
			)}

			{loading && (
				<div className="px-6 py-12 text-center text-muted-foreground">
					Loading users...
				</div>
			)}

			{!loading && !error && users.length === 0 && (
				<div className="px-6 py-12 text-center">
					<UsersIcon className="mx-auto text-muted-foreground mb-3" size={32} />
					<p className="text-muted-foreground">No users found.</p>
				</div>
			)}

			{!loading && !error && users.length > 0 && (
				// A real list: each account is one item. Previously nested
				// `<div>`s, which gave assistive technology (and a test trying
				// to scope an assertion to one account) nothing to work with.
				<ul className="divide-y divide-border">
					{users.map((u) => {
						const isSelf = u.id === currentUser?.id;
						return (
							<li
								key={u.id}
								className="px-6 py-4 flex items-center gap-4 hover:bg-accent transition-colors"
							>
								{u.avatar_url ? (
									<img
										src={u.avatar_url}
										alt={u.display_name}
										className="h-9 w-9 rounded-full object-cover shrink-0"
									/>
								) : (
									<div className="h-9 w-9 rounded-full bg-accent flex items-center justify-center text-sm text-foreground shrink-0">
										{u.display_name.charAt(0).toUpperCase()}
									</div>
								)}
								<div className="flex-1 min-w-0">
									<div className="flex items-center gap-2 flex-wrap">
										<span className="text-foreground font-medium truncate">
											{u.display_name}
										</span>
										{u.is_admin && (
											<span
												title="Admin rights are granted via your identity provider and cannot be changed here."
												className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs font-medium bg-link/10 text-link border border-link/40"
											>
												<Shield size={11} />
												Admin
											</span>
										)}
										{u.disabled && (
											<span className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-xs font-medium bg-danger/10 text-danger border border-danger/40">
												<Ban size={11} />
												Disabled
											</span>
										)}
									</div>
									<div className="flex items-center gap-2 text-xs text-muted-foreground mt-0.5">
										<span className="truncate">{u.email ?? "No email"}</span>
										<span>·</span>
										<span>Joined {formatDate(u.created_at)}</span>
									</div>
									{u.is_admin && (
										<p className="text-[11px] text-muted-foreground mt-0.5">
											Admin via identity provider (read-only)
										</p>
									)}
								</div>
								<div className="shrink-0">
									{isSelf ? (
										<span className="text-xs text-muted-foreground italic">
											You
										</span>
									) : (
										<Button
											variant="outline"
											size="sm"
											onClick={() => handleToggle(u)}
											disabled={toggleDisabledMutation.isPending}
											className={
												u.disabled
													? "border-border text-success hover:bg-success/10 hover:text-success hover:border-success/40"
													: "border-border text-danger hover:bg-danger/10 hover:text-danger hover:border-danger/40"
											}
										>
											{u.disabled ? (
												<>
													<CheckCircle2 size={14} className="mr-1.5" />
													Enable
												</>
											) : (
												<>
													<Ban size={14} className="mr-1.5" />
													Disable
												</>
											)}
										</Button>
									)}
								</div>
							</li>
						);
					})}
				</ul>
			)}

			<Pager
				pages={pages}
				totalPages={totalPages}
				endCursor={endCursor}
				disabled={loading}
			/>
		</div>
	);
}

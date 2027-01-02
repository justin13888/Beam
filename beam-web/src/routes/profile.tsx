import { useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import {
	LogOut,
	MapPin,
	Monitor,
	Pencil,
	RefreshCw,
	ShieldOff,
	User as UserIcon,
} from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { LanguagePreferencesForm } from "@/components/LanguagePreferencesForm";
import { SkipSettingsForm } from "@/components/SkipSettingsForm";
import { StacksAccountSection } from "@/components/StacksAccountSection";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useAuth } from "@/hooks/auth";
import { usePageTitle } from "@/hooks/usePageTitle";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";
import { requireSignIn } from "@/lib/routeGuards";

type Session = components["schemas"]["SessionSummary"];

export const Route = createFileRoute("/profile")({
	beforeLoad: requireSignIn,
	component: ProfilePage,
});

/** `created_at`/`last_active_at` arrive as RFC 3339 date-times. */
function formatDateTime(at: string): string {
	return new Date(at).toLocaleString(undefined, {
		dateStyle: "medium",
		timeStyle: "short",
	});
}

/** Short relative label for an RFC 3339 date-time (falls back to a date). */
function formatRelative(at: string): string {
	const diffSecs = Math.floor((Date.now() - new Date(at).getTime()) / 1000);
	if (diffSecs < 60) return "Just now";
	const diffMins = Math.floor(diffSecs / 60);
	if (diffMins < 60) return `${diffMins}m ago`;
	const diffHrs = Math.floor(diffMins / 60);
	if (diffHrs < 24) return `${diffHrs}h ago`;
	const diffDays = Math.floor(diffHrs / 24);
	if (diffDays < 30) return `${diffDays}d ago`;
	return new Date(at).toLocaleDateString();
}

/** The server refuses a longer one. */
const NAME_MAX_LENGTH = 64;

/** Renames a session in place. Answers `true` once it is stored. */
function RenameForm({
	session,
	onRename,
	onClose,
}: {
	session: Session;
	onRename: (id: string, name: string) => Promise<boolean>;
	onClose: () => void;
}) {
	const [name, setName] = useState(session.name);
	const [isSaving, setIsSaving] = useState(false);
	return (
		<form
			className="flex flex-wrap items-center gap-2"
			onSubmit={async (event) => {
				event.preventDefault();
				setIsSaving(true);
				if (await onRename(session.id, name.trim())) onClose();
				else setIsSaving(false);
			}}
		>
			<Input
				autoFocus
				aria-label="Device name"
				value={name}
				maxLength={NAME_MAX_LENGTH}
				onChange={(event) => setName(event.target.value)}
				className="h-8 w-56"
			/>
			<Button type="submit" size="sm" disabled={isSaving || !name.trim()}>
				Save
			</Button>
			<Button type="button" size="sm" variant="ghost" onClick={onClose}>
				Cancel
			</Button>
		</form>
	);
}

function SessionRow({
	session,
	onRevoke,
	onRename,
	revoking,
}: {
	session: Session;
	onRevoke: (id: string) => void;
	onRename: (id: string, name: string) => Promise<boolean>;
	revoking: boolean;
}) {
	const [isRenaming, setIsRenaming] = useState(false);
	return (
		<li className="flex flex-col gap-3 rounded-lg bg-card border border-border p-4 sm:flex-row sm:items-center sm:justify-between">
			<div className="min-w-0 space-y-1">
				<div className="flex items-center gap-2 text-foreground">
					<Monitor size={16} className="text-link shrink-0" />
					{isRenaming ? (
						<RenameForm
							session={session}
							onRename={onRename}
							onClose={() => setIsRenaming(false)}
						/>
					) : (
						<>
							<span className="font-medium truncate">{session.name}</span>
							{session.current && (
								<span className="shrink-0 rounded border border-link/40 bg-link/10 px-2 py-0.5 text-xs font-medium text-link">
									This device
								</span>
							)}
							<Button
								variant="ghost"
								size="sm"
								aria-label={`Rename ${session.name}`}
								onClick={() => setIsRenaming(true)}
							>
								<Pencil size={14} />
							</Button>
						</>
					)}
				</div>
				<div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
					<span className="flex items-center gap-1.5">
						<MapPin size={12} className="text-muted-foreground" />
						{session.ip}
					</span>
					<span title={formatDateTime(session.created_at)}>
						Created {formatDateTime(session.created_at)}
					</span>
					<span title={formatDateTime(session.last_active_at)}>
						Last active {formatRelative(session.last_active_at)}
					</span>
				</div>
			</div>
			<Button
				variant="outline"
				onClick={() => onRevoke(session.id)}
				disabled={revoking}
				className="shrink-0 border-border text-foreground hover:bg-danger/10 hover:text-danger hover:border-danger/40"
			>
				{revoking ? <RefreshCw size={16} className="animate-spin" /> : "Revoke"}
			</Button>
		</li>
	);
}

export function ProfilePage() {
	const { user, isAuthenticated, logout, refresh } = useAuth();
	usePageTitle("Profile");
	const queryClient = useQueryClient();

	const {
		data,
		isLoading: sessionsLoading,
		error: sessionsError,
		refetch: refetchSessions,
	} = useQuery({
		queryKey: ["sessions"],
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/sessions", {
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load active sessions");
			return data;
		},
		enabled: isAuthenticated,
	});

	const handleRevoke = async (id: string) => {
		try {
			const { error, response } = await apiClient.DELETE("/v1/sessions/{id}", {
				params: { path: { id } },
				credentials: "include",
			});
			if (error || !response.ok)
				throw apiError(error, "Failed to revoke session");
			toast.success("Session revoked");
			await queryClient.invalidateQueries({ queryKey: ["sessions"] });
			// This device's own session may be the one that ended: without it
			// there is nobody signed in here any more.
			await refresh();
		} catch (err) {
			toast.error(
				`Failed to revoke session: ${err instanceof Error ? err.message : "unknown error"}`,
			);
		}
	};

	const handleRename = async (id: string, name: string): Promise<boolean> => {
		try {
			const { error } = await apiClient.PATCH("/v1/sessions/{id}", {
				params: { path: { id } },
				body: { name },
				credentials: "include",
			});
			if (error) throw apiError(error, "The server did not answer");
			await queryClient.invalidateQueries({ queryKey: ["sessions"] });
			return true;
		} catch (err) {
			toast.error(
				`Failed to rename the device: ${err instanceof Error ? err.message : "unknown error"}`,
			);
			return false;
		}
	};

	const handleSignOutAll = async () => {
		if (
			!confirm(
				"Sign out of every session on all devices? You will be signed out here too and will need to sign in again.",
			)
		) {
			return;
		}
		try {
			const { error, response } = await apiClient.POST("/v1/logout-all", {
				credentials: "include",
			});
			if (error || !response.ok) throw apiError(error, "Failed to sign out");
			toast.success("Signed out of all sessions");
			// logout-all revokes *all* sessions including the current one and
			// clears the cookie, so route through the local logout flow to clear
			// auth state and land on /login.
			await logout();
		} catch (err) {
			toast.error(
				`Failed to sign out of all sessions: ${err instanceof Error ? err.message : "unknown error"}`,
			);
		}
	};

	const sessions = data?.items ?? [];

	return (
		<div className="container mx-auto max-w-2xl py-12 px-4">
			<div className="rounded-xl bg-muted p-8 shadow-2xl border border-border">
				<div className="flex items-center space-x-4 mb-8">
					<div className="h-16 w-16 rounded-full bg-primary flex items-center justify-center">
						<UserIcon
							size={32}
							className="text-primary-foreground"
							aria-hidden
						/>
					</div>
					<div>
						<h1 className="text-2xl font-bold text-foreground">
							{user?.display_name}
						</h1>
						<p className="text-muted-foreground">{user?.email}</p>
					</div>
				</div>

				<div className="space-y-6">
					<div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
						<div className="p-4 rounded-lg bg-card border border-border">
							<p className="text-sm text-muted-foreground mb-1">User ID</p>
							<p className="font-mono text-sm text-foreground truncate">
								{user?.id}
							</p>
						</div>
					</div>

					<div className="pt-6 border-t border-border">
						<Button
							variant="destructive"
							onClick={() => logout()}
							className="w-full sm:w-auto"
						>
							<LogOut size={18} className="mr-2" />
							Sign Out
						</Button>
					</div>
				</div>
			</div>

			{/* Playback languages */}
			<div className="mt-8 rounded-xl bg-muted p-8 shadow-2xl border border-border">
				<h2 className="mb-2 text-xl font-bold text-foreground">
					Playback languages
				</h2>
				<p className="mb-6 text-sm text-muted-foreground">
					The audio and subtitles every title starts on, on every device.
				</p>
				<LanguagePreferencesForm />
			</div>

			{/* Skipping */}
			<div className="mt-8 rounded-xl bg-muted p-8 shadow-2xl border border-border">
				<h2 className="mb-2 text-xl font-bold text-foreground">Skipping</h2>
				<p className="mb-6 text-sm text-muted-foreground">
					What this browser does when one of these plays.
				</p>
				<SkipSettingsForm />
			</div>

			<StacksAccountSection />

			{/* Active sessions */}
			<div className="mt-8 rounded-xl bg-muted p-8 shadow-2xl border border-border">
				<div className="flex items-center justify-between mb-2">
					<h2 className="text-xl font-bold text-foreground">Active sessions</h2>
					<Button
						onClick={() => refetchSessions()}
						variant="outline"
						className="border-border text-foreground hover:bg-accent hover:text-foreground"
					>
						<RefreshCw size={16} className="mr-2" />
						Refresh
					</Button>
				</div>
				<p className="text-sm text-muted-foreground mb-6">
					Devices currently signed in to your account.
				</p>

				{sessionsLoading ? (
					<div className="flex items-center gap-3 text-muted-foreground py-8">
						<RefreshCw className="animate-spin" size={18} />
						<span>Loading sessions...</span>
					</div>
				) : sessionsError ? (
					<div className="space-y-4 py-4">
						<p className="text-danger">Error: {sessionsError.message}</p>
						<Button
							onClick={() => refetchSessions()}
							variant="outline"
							className="border-border text-foreground hover:bg-accent"
						>
							Retry
						</Button>
					</div>
				) : sessions.length === 0 ? (
					<p className="text-muted-foreground py-4">No active sessions.</p>
				) : (
					<>
						<ul className="space-y-3">
							{sessions.map((session) => (
								<SessionRow
									key={session.id}
									session={session}
									onRevoke={handleRevoke}
									onRename={handleRename}
									revoking={false}
								/>
							))}
						</ul>
						<div className="pt-6 mt-6 border-t border-border">
							<Button
								variant="destructive"
								onClick={handleSignOutAll}
								className="w-full sm:w-auto"
							>
								<ShieldOff size={18} className="mr-2" />
								Sign out all sessions
							</Button>
							<p className="text-xs text-muted-foreground mt-2">
								Signs out every device, including this one.
							</p>
						</div>
					</>
				)}
			</div>
		</div>
	);
}

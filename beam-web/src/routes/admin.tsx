import { createFileRoute, redirect, useNavigate } from "@tanstack/react-router";
import {
	Activity,
	PlayCircle,
	ScrollText,
	Shield,
	Users as UsersIcon,
} from "lucide-react";
import { LogsTab } from "@/components/admin/LogsTab";
import { PlaybackTab } from "@/components/admin/PlaybackTab";
import { StatusTab } from "@/components/admin/StatusTab";
import { UsersTab } from "@/components/admin/UsersTab";
import { RouteError } from "../components/RouteError";
import { useAuth } from "../hooks/auth";

/** Which admin tab is active. Kept in the URL (`?tab=`) so a view is
 * shareable/bookmarkable, matching the repo's URL-state idiom. */
export type AdminTab = "users" | "status" | "playback" | "logs";

export interface AdminSearch {
	tab: AdminTab;
}

const ADMIN_TABS: readonly AdminTab[] = ["users", "status", "playback", "logs"];

/** Narrow navigation contract the page needs; satisfied by the router's
 * `useNavigate` and trivially fakeable in tests. */
export type AdminNavigate = (opts: {
	search: AdminSearch | ((prev: AdminSearch) => AdminSearch);
	replace?: boolean;
}) => void;

export const Route = createFileRoute("/admin")({
	validateSearch: (search: Record<string, unknown>): AdminSearch => ({
		tab: ADMIN_TABS.includes(search.tab as AdminTab)
			? (search.tab as AdminTab)
			: "logs",
	}),
	beforeLoad: ({ context, location }) => {
		if (!context.auth.isAuthenticated) {
			throw redirect({ to: "/login", search: { redirect: location.href } });
		}
		if (!context.auth.user?.is_admin) {
			throw redirect({ to: "/" });
		}
	},
	errorComponent: RouteError,
	component: RouteComponent,
});

function RouteComponent() {
	const { tab } = Route.useSearch();
	const navigate = useNavigate({ from: Route.fullPath });
	return (
		<AdminPage
			tab={tab}
			navigate={(opts) =>
				navigate({ search: opts.search, replace: opts.replace })
			}
		/>
	);
}

function TabBar({ tab, navigate }: { tab: AdminTab; navigate: AdminNavigate }) {
	const tabs: { id: AdminTab; label: string; icon: typeof UsersIcon }[] = [
		{ id: "users", label: "Users", icon: UsersIcon },
		{ id: "status", label: "Status", icon: Activity },
		{ id: "playback", label: "Playback", icon: PlayCircle },
		{ id: "logs", label: "Logs", icon: ScrollText },
	];
	return (
		<div className="mb-8 flex overflow-hidden rounded-lg border border-gray-700 w-fit">
			{tabs.map(({ id, label, icon: Icon }) => (
				<button
					key={id}
					type="button"
					aria-current={tab === id ? "page" : undefined}
					onClick={() => navigate({ search: (prev) => ({ ...prev, tab: id }) })}
					className={`inline-flex items-center gap-2 px-4 py-2 text-sm font-medium transition-colors ${
						tab === id
							? "bg-cyan-600 text-white"
							: "bg-gray-800 text-gray-400 hover:bg-gray-700 hover:text-white"
					}`}
				>
					<Icon size={15} />
					{label}
				</button>
			))}
		</div>
	);
}

export function AdminPage({
	tab,
	navigate,
}: {
	tab: AdminTab;
	navigate: AdminNavigate;
}) {
	const { user } = useAuth();

	return (
		<div className="min-h-screen bg-gradient-to-br from-gray-950 via-gray-900 to-gray-950">
			<div className="max-w-6xl mx-auto px-6 py-12">
				<div className="flex items-center justify-between mb-8">
					<div className="flex items-center gap-3">
						<Shield className="text-cyan-400" size={28} />
						<div>
							<h1 className="text-3xl font-bold text-white">Admin Dashboard</h1>
							<p className="text-gray-400 text-sm mt-1">
								Users, system status, playback, and administrative logs
							</p>
						</div>
					</div>
					<span className="text-sm text-gray-500">
						Logged in as{" "}
						<span className="text-gray-300 font-medium">
							{user?.display_name}
						</span>
					</span>
				</div>

				<TabBar tab={tab} navigate={navigate} />

				{tab === "users" && <UsersTab />}
				{tab === "status" && <StatusTab />}
				{tab === "playback" && <PlaybackTab />}
				{tab === "logs" && <LogsTab />}
			</div>
		</div>
	);
}

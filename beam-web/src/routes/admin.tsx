import { createFileRoute, redirect, useNavigate } from "@tanstack/react-router";
import {
	Activity,
	BarChart3,
	PlayCircle,
	ScrollText,
	Shield,
	Tags,
	Users as UsersIcon,
} from "lucide-react";
import { LibraryReportTab } from "@/components/admin/LibraryReportTab";
import { LogsTab } from "@/components/admin/LogsTab";
import {
	ENRICHMENT_FILTERS,
	type EnrichmentFilter,
	MetadataTab,
} from "@/components/admin/MetadataTab";
import { PlaybackTab } from "@/components/admin/PlaybackTab";
import { StatusTab } from "@/components/admin/StatusTab";
import { UsersTab } from "@/components/admin/UsersTab";
import { RouteError } from "../components/RouteError";
import { useAuth } from "../hooks/auth";

/** Which admin tab is active. Kept in the URL (`?tab=`) so a view is
 * shareable/bookmarkable, matching the repo's URL-state idiom. */
export type AdminTab =
	"users" | "status" | "metadata" | "playback" | "report" | "logs";

export interface AdminSearch {
	tab: AdminTab;
	/** The metadata tab's list: titles of this enrichment status. The
	 * unmatched ones when absent. */
	status?: EnrichmentFilter;
	/** The id of the title the metadata tab has open. */
	media?: string;
}

const ADMIN_TABS: readonly AdminTab[] = [
	"users",
	"status",
	"metadata",
	"playback",
	"report",
	"logs",
];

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
		status: ENRICHMENT_FILTERS.includes(search.status as EnrichmentFilter)
			? (search.status as EnrichmentFilter)
			: undefined,
		media:
			typeof search.media === "string" && search.media !== ""
				? search.media
				: undefined,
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
	const search = Route.useSearch();
	const navigate = useNavigate({ from: Route.fullPath });
	return (
		<AdminPage
			search={search}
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
		{ id: "metadata", label: "Metadata", icon: Tags },
		{ id: "playback", label: "Playback", icon: PlayCircle },
		{ id: "report", label: "Library report", icon: BarChart3 },
		{ id: "logs", label: "Logs", icon: ScrollText },
	];
	return (
		<div className="mb-8 flex max-w-full overflow-x-auto rounded-lg border border-gray-700 w-fit">
			{tabs.map(({ id, label, icon: Icon }) => (
				<button
					key={id}
					type="button"
					aria-current={tab === id ? "page" : undefined}
					onClick={() => navigate({ search: { tab: id } })}
					className={`inline-flex shrink-0 items-center gap-2 px-4 py-2 text-sm font-medium transition-colors ${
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
	search,
	navigate,
}: {
	search: AdminSearch;
	navigate: AdminNavigate;
}) {
	const { user } = useAuth();
	const { tab, status, media } = search;

	return (
		<div className="min-h-screen bg-gradient-to-br from-gray-950 via-gray-900 to-gray-950">
			<div className="max-w-6xl mx-auto px-6 py-12">
				<div className="flex items-center justify-between mb-8">
					<div className="flex items-center gap-3">
						<Shield className="text-cyan-400" size={28} />
						<div>
							<h1 className="text-3xl font-bold text-white">Admin Dashboard</h1>
							<p className="text-gray-400 text-sm mt-1">
								Users, system status, metadata, playback, and administrative
								logs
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
				{tab === "metadata" && (
					<MetadataTab
						filter={status ?? "unmatched"}
						mediaId={media}
						onFilter={(next) => navigate({ search: { tab, status: next } })}
						onOpenTitle={(next) =>
							navigate({ search: { tab, status, media: next } })
						}
					/>
				)}
				{tab === "report" && <LibraryReportTab />}
				{tab === "playback" && <PlaybackTab />}
				{tab === "logs" && <LogsTab />}
			</div>
		</div>
	);
}

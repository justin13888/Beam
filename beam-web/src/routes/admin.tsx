import { createFileRoute, redirect, useNavigate } from "@tanstack/react-router";
import {
	Activity,
	AlertTriangle,
	BarChart3,
	Flag,
	Gauge,
	Link2,
	MonitorPlay,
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
import { ProblemsTab } from "@/components/admin/ProblemsTab";
import { ReportsTab } from "@/components/admin/ReportsTab";
import { StacksLinkTab } from "@/components/admin/StacksLinkTab";
import { StatusTab } from "@/components/admin/StatusTab";
import { StreamsTab } from "@/components/admin/StreamsTab";
import { UploadLimitsTab } from "@/components/admin/UploadLimitsTab";
import { UsersTab } from "@/components/admin/UsersTab";
import { RouteError } from "../components/RouteError";
import { useAuth } from "../hooks/auth";
import { usePageTitle } from "../hooks/usePageTitle";
import { requireSignIn } from "../lib/routeGuards";

/** Which admin tab is active. Kept in the URL (`?tab=`) so a view is
 * shareable/bookmarkable, matching the repo's URL-state idiom. */
export type AdminTab =
	| "problems"
	| "users"
	| "streams"
	| "uploads"
	| "status"
	| "metadata"
	| "reports"
	| "playback"
	| "report"
	| "stacks"
	| "logs";

export interface AdminSearch {
	tab: AdminTab;
	/** The metadata tab's list: titles of this enrichment status. The
	 * unmatched ones when absent. */
	status?: EnrichmentFilter;
	/** The id of the title the metadata tab has open. */
	media?: string;
}

const ADMIN_TABS: readonly {
	id: AdminTab;
	label: string;
	icon: typeof UsersIcon;
}[] = [
	{ id: "problems", label: "Problems", icon: AlertTriangle },
	{ id: "users", label: "Users", icon: UsersIcon },
	{ id: "streams", label: "Streams", icon: MonitorPlay },
	{ id: "uploads", label: "Upload limits", icon: Gauge },
	{ id: "status", label: "Status", icon: Activity },
	{ id: "metadata", label: "Metadata", icon: Tags },
	{ id: "reports", label: "Title reports", icon: Flag },
	{ id: "playback", label: "Playback", icon: PlayCircle },
	{ id: "report", label: "Library report", icon: BarChart3 },
	{ id: "stacks", label: "Stacks", icon: Link2 },
	{ id: "logs", label: "Logs", icon: ScrollText },
];

/** Narrow navigation contract the page needs; satisfied by the router's
 * `useNavigate` and trivially fakeable in tests. */
export type AdminNavigate = (opts: {
	search: AdminSearch | ((prev: AdminSearch) => AdminSearch);
	replace?: boolean;
}) => void;

export const Route = createFileRoute("/admin")({
	validateSearch: (search: Record<string, unknown>): AdminSearch => ({
		tab: ADMIN_TABS.find(({ id }) => id === search.tab)?.id ?? "logs",
		status: ENRICHMENT_FILTERS.includes(search.status as EnrichmentFilter)
			? (search.status as EnrichmentFilter)
			: undefined,
		media:
			typeof search.media === "string" && search.media !== ""
				? search.media
				: undefined,
	}),
	beforeLoad: ({ context, location }) => {
		requireSignIn({ context, location });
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
	return (
		<div className="mb-8 flex max-w-full overflow-x-auto rounded-lg border border-border w-fit">
			{ADMIN_TABS.map(({ id, label, icon: Icon }) => (
				<button
					key={id}
					type="button"
					aria-current={tab === id ? "page" : undefined}
					onClick={() => navigate({ search: { tab: id } })}
					className={`inline-flex shrink-0 items-center gap-2 px-4 py-2 text-sm font-medium transition-colors ${
						tab === id
							? "bg-primary text-primary-foreground"
							: "bg-muted text-muted-foreground hover:bg-accent hover:text-foreground"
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
	usePageTitle(`Admin: ${ADMIN_TABS.find(({ id }) => id === tab)?.label}`);

	return (
		<div className="min-h-screen">
			<div className="max-w-6xl mx-auto px-4 py-8 sm:px-6 sm:py-12">
				<div className="flex flex-wrap items-center justify-between gap-3 mb-8">
					<div className="flex items-center gap-3">
						<Shield className="text-link" size={28} />
						<div>
							<h1 className="text-3xl font-bold text-foreground">
								Admin Dashboard
							</h1>
							<p className="text-muted-foreground text-sm mt-1">
								Problems, users, streams, upload limits, system status,
								metadata, title reports, playback, Stacks, and administrative
								logs
							</p>
						</div>
					</div>
					<span className="text-sm text-muted-foreground">
						Logged in as{" "}
						<span className="text-foreground font-medium">
							{user?.display_name}
						</span>
					</span>
				</div>

				<TabBar tab={tab} navigate={navigate} />

				{tab === "problems" && <ProblemsTab />}
				{tab === "users" && <UsersTab />}
				{tab === "streams" && <StreamsTab />}
				{tab === "uploads" && <UploadLimitsTab />}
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
				{tab === "reports" && <ReportsTab />}
				{tab === "report" && <LibraryReportTab />}
				{tab === "playback" && <PlaybackTab />}
				{tab === "stacks" && <StacksLinkTab />}
				{tab === "logs" && <LogsTab />}
			</div>
		</div>
	);
}

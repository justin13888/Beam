import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { parseTitleSearch, TitleBrowser } from "@/components/TitleBrowser";
import { useAuth } from "@/hooks/auth";
import { usePageTitle } from "@/hooks/usePageTitle";
import { requireSignIn } from "@/lib/routeGuards";

export const Route = createFileRoute("/explore")({
	validateSearch: parseTitleSearch,
	beforeLoad: requireSignIn,
	component: RouteComponent,
});

function RouteComponent() {
	const search = Route.useSearch();
	const navigate = useNavigate({ from: Route.fullPath });
	const { user } = useAuth();
	usePageTitle("Explore");
	return (
		<div className="container mx-auto p-4">
			<h1 className="mb-6 text-2xl font-bold">Explore</h1>
			<TitleBrowser
				search={search}
				navigate={(opts) =>
					navigate({ search: opts.search, replace: opts.replace })
				}
				emptyMessage={
					user?.is_admin
						? "No media indexed yet. Create a library and scan it from the Libraries page."
						: "No media indexed yet."
				}
			/>
		</div>
	);
}

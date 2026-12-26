import { createFileRoute, redirect, useNavigate } from "@tanstack/react-router";
import { parseTitleSearch, TitleBrowser } from "@/components/TitleBrowser";
import { useAuth } from "@/hooks/auth";

export const Route = createFileRoute("/explore")({
	validateSearch: parseTitleSearch,
	beforeLoad: ({ context, location }) => {
		if (!context.auth.isAuthenticated) {
			throw redirect({
				to: "/login",
				search: { redirect: location.href },
			});
		}
	},
	component: RouteComponent,
});

function RouteComponent() {
	const search = Route.useSearch();
	const navigate = useNavigate({ from: Route.fullPath });
	const { user } = useAuth();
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

import { TanStackDevtools } from "@tanstack/react-devtools";
import type { QueryClient } from "@tanstack/react-query";
import {
	createRootRouteWithContext,
	Link,
	Outlet,
} from "@tanstack/react-router";
import { TanStackRouterDevtoolsPanel } from "@tanstack/react-router-devtools";
import Header from "../components/Header";
import { RouteError } from "../components/RouteError";
import { Button } from "../components/ui/button";
import type { AuthContextType } from "../hooks/auth";
import { usePageTitle } from "../hooks/usePageTitle";
import TanStackQueryDevtools from "../integrations/tanstack-query/devtools";

interface MyRouterContext {
	queryClient: QueryClient;
	auth: AuthContextType;
}

export const Route = createRootRouteWithContext<MyRouterContext>()({
	errorComponent: RouteError,
	notFoundComponent: NotFound,
	component: () => (
		<>
			<Header />
			<main>
				<Outlet />
			</main>
			<DevtoolsPanel />
		</>
	),
});

/** What an address no page has shows, whoever is asking. */
function NotFound() {
	usePageTitle("Page not found");
	return (
		<div className="flex min-h-[60vh] flex-col items-center justify-center gap-4 p-4 text-center">
			<h1 className="text-2xl font-bold">Page not found</h1>
			<p className="text-muted-foreground">
				Nothing in Beam has this address. The link may be old or mistyped.
			</p>
			<Button asChild>
				<Link to="/">Go to home</Link>
			</Button>
		</div>
	);
}

/**
 * Devtools, mounted only when running under the dev server.
 *
 * They were previously unconditional, so the panel and both plugins shipped in
 * the production bundle -- and, less visibly, they made the root route
 * unmountable outside a browser: the devtools core throws "Devtools is not
 * mounted" when React tears the tree down, which is the first thing any test
 * of a real router does.
 *
 * The condition is `MODE === "development"` rather than `DEV`, which is merely
 * "not a production build" and so is also true under the test runner.
 */
function DevtoolsPanel() {
	if (import.meta.env.MODE !== "development") {
		return null;
	}
	return (
		<TanStackDevtools
			config={{
				position: "bottom-right",
			}}
			plugins={[
				{
					name: "Tanstack Router",
					render: <TanStackRouterDevtoolsPanel />,
				},
				TanStackQueryDevtools,
			]}
		/>
	);
}

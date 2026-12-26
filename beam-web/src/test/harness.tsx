import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
	createMemoryHistory,
	createRouter,
	type RouterHistory,
} from "@tanstack/react-router";
import {
	type RenderResult,
	render,
	screen,
	waitFor,
} from "@testing-library/react";
import { App } from "@/components/App";
import { type AuthContextType, AuthProvider } from "@/hooks/auth";
import { routeTree } from "@/routeTree.gen";

/**
 * Render the application at `path` with a **real** router.
 *
 * The route tests used to `vi.mock("@tanstack/react-router")` wholesale, which
 * replaced `createFileRoute` with a function returning its own options object.
 * Everything the router is responsible for therefore never ran: `beforeLoad`
 * guards, `validateSearch` parsers, loaders, and `errorComponent` wiring were
 * all dead code as far as the suite was concerned, while the tests still read
 * as if they covered the routes.
 *
 * This mounts the generated route tree over `createMemoryHistory`, so
 * navigating to a guarded path really runs its guard and a redirect really
 * lands somewhere. HTTP goes through MSW (see `src/test/handlers.ts`) rather
 * than a mocked `apiClient`, so URL construction, query serialization, and
 * error-body shapes are exercised too.
 */
export function renderRoute(
	path: string,
	options: { queryClient?: QueryClient } = {},
): RenderResult & { getLocation: () => string; history: RouterHistory } {
	const queryClient =
		options.queryClient ??
		new QueryClient({
			defaultOptions: {
				// A test asserting an error state should see it on the first
				// response, not after three silent retries.
				queries: { retry: false },
				mutations: { retry: false },
			},
		});

	const history = createMemoryHistory({ initialEntries: [path] });
	const createAppRouter = () =>
		createRouter({
			routeTree,
			history,
			context: {
				queryClient,
				// Overwritten by `App`, exactly as in `main.tsx`.
				auth: undefined as unknown as AuthContextType,
			},
			defaultPendingMinMs: 0,
		});

	const result = render(
		<AuthProvider>
			<QueryClientProvider client={queryClient}>
				<App createRouter={createAppRouter} queryClient={queryClient} />
			</QueryClientProvider>
		</AuthProvider>,
	);

	return {
		...result,
		history,
		getLocation: () => history.location.href,
	};
}

/** Wait until the initial auth check has resolved and the router has mounted. */
export async function waitForRouter(): Promise<void> {
	await waitFor(() => {
		if (screen.queryByText("Loading Beam...") !== null) {
			throw new Error("still waiting for the initial GET /v1/me");
		}
	});
}

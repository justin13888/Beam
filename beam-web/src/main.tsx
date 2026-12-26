import { createBrowserHistory, createRouter } from "@tanstack/react-router";
import { StrictMode } from "react";
import ReactDOM from "react-dom/client";

import * as TanStackQueryProvider from "./integrations/tanstack-query/root-provider.tsx";

// Import the generated route tree
import { routeTree } from "./routeTree.gen";

import "./styles.css";

import { App } from "./components/App";
import { AuthProvider } from "./hooks/auth";

const TanStackQueryProviderContext = TanStackQueryProvider.getContext();
const history = createBrowserHistory();

/** A router over the one history, for one viewer (see `App`). */
const createAppRouter = () =>
	createRouter({
		routeTree,
		history,
		context: {
			...TanStackQueryProviderContext,
			// biome-ignore lint/style/noNonNullAssertion: intentional placeholder overwritten by App
			auth: undefined!,
		},
		defaultPreload: "intent",
		scrollRestoration: true,
		defaultStructuralSharing: true,
		defaultPreloadStaleTime: 0,
	});

// Register the router for type safety
declare module "@tanstack/react-router" {
	interface Register {
		router: ReturnType<typeof createAppRouter>;
	}
}

// Render the app
const rootElement = document.getElementById("app");
if (rootElement && !rootElement.innerHTML) {
	const root = ReactDOM.createRoot(rootElement);
	root.render(
		<StrictMode>
			<AuthProvider>
				<TanStackQueryProvider.Provider {...TanStackQueryProviderContext}>
					<App
						createRouter={createAppRouter}
						queryClient={TanStackQueryProviderContext.queryClient}
					/>
				</TanStackQueryProvider.Provider>
			</AuthProvider>
		</StrictMode>,
	);
}

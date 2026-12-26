import type { QueryClient } from "@tanstack/react-query";
import { type AnyRouter, RouterProvider } from "@tanstack/react-router";
import { Loader2, WifiOff } from "lucide-react";
import { useEffect, useLayoutEffect, useState } from "react";
import { Toaster } from "sonner";
import { Button } from "@/components/ui/button";
import { useAuth } from "@/hooks/auth";
import { startTheme, useTheme } from "@/lib/theme";

interface PagesProps {
	/** A router over the app's one history, with no viewer's pages in it. */
	createRouter: () => AnyRouter;
	queryClient: QueryClient;
}

/** The app: the theme it wears, and the pages of whoever is signed in. */
export function App(props: PagesProps) {
	const { theme } = useTheme();
	// Before the first paint, so a page is never drawn in the other theme.
	useLayoutEffect(startTheme, []);
	return (
		<>
			<Pages {...props} />
			<Toaster theme={theme} position="top-right" richColors />
		</>
	);
}

/**
 * The pages, for one viewer at a time.
 *
 * A route's `beforeLoad` reads who is signed in without waiting, so no page is
 * mounted until `GET /v1/me` has answered. When that person changes -- a
 * session the server refuses mid-use, a sign-out, another tab signing someone
 * else in -- every page is taken down at once and everything read for them is
 * dropped. The next viewer gets a router of their own at the same address,
 * whose guards run from the start: they send a visitor who is not signed in to
 * sign in and back.
 */
function Pages({ createRouter, queryClient }: PagesProps) {
	const auth = useAuth();
	const { hasSignedOut } = auth;
	const userId = auth.user?.id ?? null;
	const isReady = !auth.isLoading && !auth.isUnreachable;
	/** Whose pages are mounted; undefined until the first answer. */
	const [shown, setShown] = useState<{
		userId: string | null;
		router: AnyRouter;
	}>();

	useEffect(() => {
		if (!isReady || shown?.userId === userId) return;
		const router = createRouter();
		if (shown) {
			queryClient.clear();
			// Someone who asked to sign out is done with the page they were on;
			// one whose session ended comes back to it.
			if (hasSignedOut) router.history.replace("/login");
		}
		setShown({ userId, router });
	}, [isReady, shown, userId, hasSignedOut, createRouter, queryClient]);

	if (auth.isUnreachable) return <Unreachable onRetry={auth.refresh} />;
	if (!isReady || shown?.userId !== userId) return <Loading />;
	return <RouterProvider router={shown.router} context={{ auth }} />;
}

function Loading() {
	return (
		<output className="flex min-h-screen items-center justify-center text-muted-foreground">
			<Loader2 className="mr-2 animate-spin" size={20} aria-hidden />
			Loading Beam...
		</output>
	);
}

/** The server could not say who is signed in, which is not an answer of
 * "nobody": sending the viewer to sign in would fail the same way. */
function Unreachable({ onRetry }: { onRetry: () => Promise<void> }) {
	const [isRetrying, setIsRetrying] = useState(false);
	return (
		<main className="flex min-h-screen flex-col items-center justify-center gap-4 p-4 text-center">
			<WifiOff size={40} className="text-warning" aria-hidden />
			<h1 className="text-xl font-semibold">Beam can't reach its server</h1>
			<p className="text-muted-foreground">
				Check your connection, or that the server is running.
			</p>
			<Button
				disabled={isRetrying}
				onClick={() => {
					setIsRetrying(true);
					void onRetry().finally(() => setIsRetrying(false));
				}}
			>
				Try again
			</Button>
		</main>
	);
}

import { redirect } from "@tanstack/react-router";
import type { AuthContextType } from "@/hooks/auth";

/**
 * A page's `beforeLoad`: a visitor who is not signed in is sent to sign in,
 * and comes back to this page afterwards. Every page but `/login` has it, so
 * none has to say what it would show nobody.
 */
export function requireSignIn({
	context,
	location,
}: {
	context: { auth: AuthContextType };
	location: { href: string };
}): void {
	if (!context.auth.isAuthenticated) {
		throw redirect({ to: "/login", search: { redirect: location.href } });
	}
}

/**
 * The page a `redirect` parameter names, or home. Anyone can write the
 * parameter into a link, so only a path within the app is followed: resolved
 * as a browser would, `//host` and `/\host` are other sites.
 */
export function returnPath(target: string | undefined): string {
	const app = window.location.origin;
	if (!target?.startsWith("/")) return "/";
	try {
		const url = new URL(target, app);
		return url.origin === app ? url.pathname + url.search + url.hash : "/";
	} catch {
		return "/";
	}
}

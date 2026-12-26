import { createFileRoute, redirect } from "@tanstack/react-router";
import { LogIn } from "lucide-react";
import { Button } from "../components/ui/button";
import { useAuth } from "../hooks/auth";
import { usePageTitle } from "../hooks/usePageTitle";
import { returnPath } from "../lib/routeGuards";

export const Route = createFileRoute("/login")({
	validateSearch: (search: Record<string, unknown>): { redirect?: string } => ({
		redirect: typeof search.redirect === "string" ? search.redirect : undefined,
	}),
	// Already signed in, perhaps just now in another tab: on to the page.
	beforeLoad: ({ context, search }) => {
		if (context.auth.isAuthenticated) {
			throw redirect({ href: returnPath(search.redirect) });
		}
	},
	component: LoginPage,
});

export function LoginPage() {
	usePageTitle("Sign in");
	const { login } = useAuth();
	const { redirect: returnTo } = Route.useSearch();

	return (
		<div className="flex min-h-[calc(100vh-4rem)] items-center justify-center px-4 py-12 sm:px-6 lg:px-8">
			<div className="w-full max-w-md space-y-8 rounded-xl bg-card p-8 shadow-2xl border border-border text-center">
				<div>
					<h1 className="mt-6 text-center text-3xl font-extrabold text-foreground tracking-tight">
						Sign in to Beam
					</h1>
					<p className="mt-2 text-center text-sm text-muted-foreground">
						Beam uses single sign-on -- you'll be redirected to your identity
						provider to continue.
					</p>
				</div>
				<Button
					type="button"
					onClick={() => login(returnTo)}
					className="w-full"
				>
					<LogIn size={18} className="mr-2" />
					Sign in with SSO
				</Button>
			</div>
		</div>
	);
}

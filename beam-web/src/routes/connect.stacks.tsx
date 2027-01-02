import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
	createFileRoute,
	Link,
	redirect,
	useLocation,
} from "@tanstack/react-router";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { stacksAccountQuery } from "@/components/StacksAccountSection";
import { usePageTitle } from "@/hooks/usePageTitle";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";

/** Where Stacks sends the browser back to, with its answer in the fragment. */
export const Route = createFileRoute("/connect/stacks")({
	// Not `requireSignIn`, which would put the confirmation in the sign-in's
	// address. Only the session that began can use it anyway.
	beforeLoad: ({ context }) => {
		if (!context.auth.isAuthenticated) {
			throw redirect({
				to: "/login",
				search: { redirect: "/profile" },
				replace: true,
			});
		}
	},
	component: ConnectStacksPage,
});

/** The confirmation in a fragment, or why there is none. */
function readFragment(
	hash: string,
): { confirmation: string } | "cancelled" | "nothing" {
	const params = new URLSearchParams(hash);
	const confirmation = params.get("confirmation");
	if (confirmation) return { confirmation };
	return params.has("cancelled") ? "cancelled" : "nothing";
}

/** How the link stands once the server has taken the confirmation. */
function Outcome() {
	const { data } = useQuery(stacksAccountQuery);
	// What is left when the new link comes to nothing is the one before it.
	const [before] = useState(data?.replaces?.linked_at);
	if (!data?.link) {
		return (
			<p role="alert" className="text-danger">
				Your accounts are not connected: Stacks did not answer in time.
			</p>
		);
	}
	const { account_name, linked_at } = data.link;
	if (linked_at && linked_at === before) {
		return (
			<p role="alert" className="text-danger">
				The new account is not connected: Stacks did not answer in time. You are
				still connected to <strong>{account_name}</strong>.
			</p>
		);
	}
	return linked_at ? (
		<p>
			Your account is connected to <strong>{account_name}</strong> on Stacks.
		</p>
	) : (
		<p>
			Stacks is not answering. Beam keeps trying for ten minutes, and you can
			leave this page.
		</p>
	);
}

function ConnectStacksPage() {
	usePageTitle("Connect Stacks");
	const navigate = Route.useNavigate();
	const queryClient = useQueryClient();
	const { hash } = useLocation();
	const [answer] = useState(() => readFragment(hash));
	const [step, setStep] = useState<"confirming" | "confirmed" | Error>(
		"confirming",
	);
	// It works once, and React runs an effect twice in development.
	const isSent = useRef(false);

	useEffect(() => {
		if (isSent.current) return;
		isSent.current = true;
		// The confirmation is a secret, so it leaves the address and the history.
		void navigate({ to: "/connect/stacks", hash: "", replace: true });
		if (typeof answer === "string") return;
		const confirm = async () => {
			const { data, error } = await apiClient.POST(
				"/v1/me/stacks/confirmation",
				{ body: answer, credentials: "include" },
			);
			if (error) throw apiError(error, "The server did not answer");
			queryClient.setQueryData(stacksAccountQuery.queryKey, data);
			setStep("confirmed");
		};
		confirm().catch((err) =>
			setStep(err instanceof Error ? err : new Error("unknown error")),
		);
	}, [answer, navigate, queryClient]);

	let content: ReactNode;
	if (answer === "cancelled") {
		content = <p>You cancelled on Stacks. Nothing was connected.</p>;
	} else if (answer === "nothing") {
		content = <p>To connect Stacks, start from your profile.</p>;
	} else if (step === "confirming") {
		content = <p role="status">Connecting...</p>;
	} else if (step === "confirmed") {
		content = <Outcome />;
	} else {
		content = (
			<p role="alert" className="text-danger">
				Failed to connect Stacks: {step.message}
			</p>
		);
	}
	return (
		<div className="container mx-auto max-w-2xl py-12 px-4">
			<div className="space-y-4 rounded-xl bg-muted p-8 shadow-2xl border border-border text-foreground">
				<h1 className="text-2xl font-bold">Connect Stacks</h1>
				{content}
				<Link to="/profile" className="text-link hover:underline">
					Go to your profile
				</Link>
			</div>
		</div>
	);
}

import { toast } from "sonner";
import { useAuth } from "@/hooks/auth";
import { ApiError } from "@/lib/problem";

/** The problem `type` of a change refused because its session was signed in
 * too long ago. */
const RECENT_SIGN_IN_REQUIRED = "#recent-sign-in-required";

/**
 * Reports an administrator's change that failed: `failed` and the reason. One
 * refused for want of a recent sign-in comes with a way to sign in again,
 * which returns to this page.
 */
export function useFailureToast(): (failed: string, err: unknown) => void {
	const { login } = useAuth();
	return (failed, err) => {
		const reason = err instanceof Error ? err.message : "unknown error";
		const needsSignIn =
			err instanceof ApiError && err.code.endsWith(RECENT_SIGN_IN_REQUIRED);
		toast.error(
			`${failed}: ${reason}`,
			needsSignIn
				? { action: { label: "Sign in again", onClick: () => login() } }
				: undefined,
		);
	};
}

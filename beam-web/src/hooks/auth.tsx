import {
	createContext,
	type ReactNode,
	useCallback,
	useContext,
	useEffect,
	useState,
} from "react";
import type { components } from "@/api.gen";
import { env } from "@/env";
import { apiClient } from "@/lib/apiClient";
import {
	closeProgressReporter,
	openProgressReporter,
	progressReporterFor,
} from "@/lib/progressReporter";

export type User = components["schemas"]["CurrentUser"];

export interface AuthContextType {
	user: User | null;
	isAuthenticated: boolean;
	/** True until the initial `GET /v1/me` check resolves. */
	isLoading: boolean;
	/** Redirects the browser into the server's OIDC login flow. `redirectTo`
	 * must be a same-origin-relative path (e.g. `/libraries`); defaults to the
	 * current location. */
	login: (redirectTo?: string) => void;
	logout: () => Promise<void>;
	/** Re-checks `GET /v1/me`; useful right after the OIDC callback redirects
	 * back into the app. */
	refresh: () => Promise<void>;
}

/** Who is signed in, shared so every tab learns of a sign-out or a sign-in in
 * another: they share one session cookie. */
const SIGNED_IN_USER_KEY = "beam:signed-in-user";

/** How long a sign-out waits for a position still being sent. */
const SIGN_OUT_GRACE_MS = 2_000;

const AuthContext = createContext<AuthContextType | undefined>(undefined);

/** Dispatched on `window` as a sign-out begins, while the session still
 * holds: the last moment to report anything for the user. */
export const BEFORE_SIGN_OUT_EVENT = "beam:before-sign-out";

function publishSignedInUser(userId: string | null): void {
	try {
		if (userId) localStorage.setItem(SIGNED_IN_USER_KEY, userId);
		else localStorage.removeItem(SIGNED_IN_USER_KEY);
	} catch {
		// Storage is disabled: other tabs find out from the server instead.
	}
}

export function AuthProvider({ children }: { children: ReactNode }) {
	const [user, setUser] = useState<User | null>(null);
	const [isLoading, setIsLoading] = useState(true);

	const refresh = useCallback(async () => {
		const { data, response } = await apiClient.GET("/v1/me", {
			credentials: "include",
		});
		const signedIn = response.ok && data ? data : null;
		// Playback positions are reported for whoever is signed in, and for
		// nobody else: the server files a report under the cookie it comes with.
		if (signedIn) openProgressReporter(signedIn.id);
		else closeProgressReporter();
		setUser(signedIn);
		// A server that failed to answer says nothing about who is signed in.
		if (signedIn || response.status === 401) {
			publishSignedInUser(signedIn?.id ?? null);
		}
	}, []);

	useEffect(() => {
		refresh().finally(() => setIsLoading(false));
	}, [refresh]);

	const userId = user?.id ?? null;
	useEffect(() => {
		const retry = () => progressReporterFor(userId)?.retryNow();
		const onStorage = (event: StorageEvent) => {
			if (event.key !== SIGNED_IN_USER_KEY || event.newValue === userId) return;
			// The cookie is someone else's now, or nobody's.
			closeProgressReporter();
			refresh().catch(() => setUser(null));
		};
		window.addEventListener("online", retry);
		window.addEventListener("storage", onStorage);
		return () => {
			window.removeEventListener("online", retry);
			window.removeEventListener("storage", onStorage);
		};
	}, [userId, refresh]);

	useEffect(() => closeProgressReporter, []);

	const login = (redirectTo?: string) => {
		const target =
			redirectTo ?? `${window.location.pathname}${window.location.search}`;
		const url = new URL("/v1/auth/login", env.C_STREAM_SERVER_URL);
		url.searchParams.set("redirect", target);
		// Whoever comes back may not be who another tab, left open past its
		// session, is still reporting for.
		publishSignedInUser(null);
		window.location.assign(url.toString());
	};

	const logout = async () => {
		if (user) {
			// Let the position just reported land while the session is still
			// theirs, then send nothing more for them.
			window.dispatchEvent(new Event(BEFORE_SIGN_OUT_EVENT));
			await progressReporterFor(user.id)?.settle(SIGN_OUT_GRACE_MS);
			closeProgressReporter();
		}
		await apiClient
			.POST("/v1/logout", { credentials: "include" })
			.catch(console.error);
		setUser(null);
		publishSignedInUser(null);
	};

	return (
		<AuthContext.Provider
			value={{
				user,
				isAuthenticated: !!user,
				isLoading,
				login,
				logout,
				refresh,
			}}
		>
			{children}
		</AuthContext.Provider>
	);
}

export function useAuth() {
	const context = useContext(AuthContext);
	if (context === undefined) {
		throw new Error("useAuth must be used within an AuthProvider");
	}
	return context;
}

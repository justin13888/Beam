import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { ApiError } from "@/lib/problem";
import { isPermanentRefusal } from "@/lib/progressReporter";

/** Whether to ask again after `failures` of them. A request the server refuses
 * is refused the same way again, and retrying one for a session that has ended
 * only delays saying so. */
export function shouldRetry(failures: number, error: Error): boolean {
	const status = error instanceof ApiError ? error.status : null;
	const isRefusal =
		status !== null && (status === 401 || isPermanentRefusal(status));
	return !isRefusal && failures < 3;
}

export function getContext() {
	const queryClient = new QueryClient({
		defaultOptions: { queries: { retry: shouldRetry } },
	});
	return {
		queryClient,
	};
}

export function Provider({
	children,
	queryClient,
}: {
	children: React.ReactNode;
	queryClient: QueryClient;
}) {
	return (
		<QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
	);
}

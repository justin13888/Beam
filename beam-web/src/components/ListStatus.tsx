import type {
	InfiniteData,
	UseInfiniteQueryResult,
} from "@tanstack/react-query";
import { AlertTriangle, Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";

export function ListLoading() {
	return (
		<output className="flex items-center justify-center py-12 text-muted-foreground">
			<Loader2 className="mr-2 animate-spin" size={18} aria-hidden />
			Loading...
		</output>
	);
}

/** Why something did not load, and a way to ask again. It sits beside whatever
 * did load, rather than in its place. */
export function LoadError({
	message,
	onRetry,
}: {
	message: string;
	onRetry: () => void;
}) {
	return (
		<div
			role="alert"
			className="mb-4 flex flex-wrap items-center gap-3 rounded-md border border-danger/40 bg-danger/10 px-4 py-3 text-sm text-danger"
		>
			<AlertTriangle size={16} className="shrink-0" aria-hidden />
			<span className="min-w-0 flex-1">{message}</span>
			<Button variant="outline" size="sm" onClick={onRetry}>
				Try again
			</Button>
		</div>
	);
}

/** The end of a list that has more: the next page on request, or why it did
 * not come. */
export function LoadMore<Page>({
	query,
}: {
	query: Pick<
		UseInfiniteQueryResult<InfiniteData<Page>>,
		| "error"
		| "fetchNextPage"
		| "hasNextPage"
		| "isFetchingNextPage"
		| "isFetchNextPageError"
	>;
}) {
	const { error, hasNextPage, isFetchingNextPage } = query;
	if (!hasNextPage) return null;
	return (
		<div className="mt-8">
			{query.isFetchNextPageError && error && !isFetchingNextPage ? (
				<LoadError
					message={error.message}
					onRetry={() => query.fetchNextPage()}
				/>
			) : (
				<div className="flex justify-center">
					<Button
						variant="outline"
						onClick={() => query.fetchNextPage()}
						disabled={isFetchingNextPage}
					>
						{isFetchingNextPage && (
							<Loader2 className="animate-spin" size={16} aria-hidden />
						)}
						{isFetchingNextPage ? "Loading..." : "Load more"}
					</Button>
				</div>
			)}
		</div>
	);
}

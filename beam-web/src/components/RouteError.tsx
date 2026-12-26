import { type ErrorComponentProps, useRouter } from "@tanstack/react-router";
import { AlertTriangle, RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { usePageTitle } from "@/hooks/usePageTitle";
import { ApiError } from "@/lib/problem";

export function RouteError({ error, reset }: ErrorComponentProps) {
	const router = useRouter();
	usePageTitle("Something went wrong");

	const handleRetry = () => {
		reset();
		router.invalidate();
	};

	return (
		<div className="min-h-[60vh] flex p-4 items-center justify-center">
			<div className="text-center space-y-4">
				<AlertTriangle className="mx-auto text-warning" size={40} />
				<h2 className="text-xl font-semibold text-foreground">
					Something went wrong
				</h2>
				{/*
				 * An ApiError's message has already been through `apiError`,
				 * which shows the server's own `detail` only for a Beam
				 * problem document below 500 -- so it is a sentence written
				 * for a viewer, and showing it is the entire point of the
				 * error taxonomy. Anything else is an unvetted exception
				 * message and stays behind the DEV gate (NFR-108).
				 */}
				{error instanceof ApiError ? (
					<p className="text-foreground text-sm max-w-md mx-auto">
						{error.message}
					</p>
				) : (
					import.meta.env.DEV && (
						<p className="text-danger text-sm max-w-md mx-auto font-mono bg-card rounded p-3">
							{/* The router hands over whatever was thrown, which need not be an Error. */}
							{error instanceof Error ? error.message : String(error)}
						</p>
					)
				)}
				<Button onClick={handleRetry} variant="outline">
					<RefreshCw size={16} className="mr-2" />
					Try again
				</Button>
			</div>
		</div>
	);
}

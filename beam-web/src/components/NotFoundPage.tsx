import { Link } from "@tanstack/react-router";
import { Button } from "@/components/ui/button";

/** The page of something the server has no record of, or does not show this
 * viewer: it answers both alike, so this cannot tell them apart either. */
export function NotFoundPage({
	heading,
	children,
}: {
	heading: string;
	/** Why it may not be here. */
	children: string;
}) {
	return (
		<div className="container mx-auto space-y-4 p-4">
			<h1 className="text-2xl font-bold">{heading}</h1>
			<p className="text-muted-foreground">{children}</p>
			<Button asChild>
				<Link to="/explore">Explore titles</Link>
			</Button>
		</div>
	);
}

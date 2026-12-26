import { useEffect } from "react";

/** Name the browser tab after the page: `Explore · Beam`, or `Beam` alone
 * while what the page is about is still loading. */
export function usePageTitle(title?: string | null): void {
	useEffect(() => {
		document.title = title ? `${title} · Beam` : "Beam";
	}, [title]);
}

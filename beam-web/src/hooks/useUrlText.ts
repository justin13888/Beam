import { useEffect, useState } from "react";

/** How long typing must pause before it reaches the URL. */
const SETTLE_MS = 300;

/**
 * The text of a field whose settled value lives in the URL, so that typing
 * does not navigate (and send a request) on every keystroke.
 *
 * `value` is what the URL holds, and it wins: whenever it becomes something
 * this field did not put there -- back, forward, a link -- the field shows
 * that, and anything still unsettled is dropped. `commit` is called with text
 * that has settled, and answers what the URL will hold for it, which is empty
 * for text that means nothing (a year of `19x`).
 */
export function useUrlText(
	value: string,
	commit: (text: string) => string,
): [text: string, setText: (text: string) => void] {
	const [text, setText] = useState(value);
	/** What the URL held when last looked at. */
	const [seen, setSeen] = useState(value);
	/** What this field last put there, or found there. */
	const [sent, setSent] = useState(value);
	if (value !== seen) {
		setSeen(value);
		if (value !== sent) {
			setText(value);
			setSent(value);
		}
	}

	// biome-ignore lint/correctness/useExhaustiveDependencies: `commit` is new on every render, and only new text needs committing.
	useEffect(() => {
		if (text === sent) return;
		const timer = setTimeout(() => setSent(commit(text)), SETTLE_MS);
		return () => clearTimeout(timer);
	}, [text, sent]);

	return [text, setText];
}

/**
 * Which theme the app wears: the system's, unless the viewer picks one. The
 * choice belongs to this browser, so it is kept in `localStorage`, and other
 * open tabs follow it.
 *
 * The answer is written to the root element: `.dark` is what `styles.css` and
 * Tailwind's `dark:` read, and `data-theme` marks that one has been given.
 */
import { useSyncExternalStore } from "react";

export const THEME_CHOICES = ["system", "light", "dark"] as const;
export type ThemeChoice = (typeof THEME_CHOICES)[number];
export type Theme = "light" | "dark";

const STORAGE_KEY = "beam:theme";
const DARK_QUERY = "(prefers-color-scheme: dark)";

let choice: ThemeChoice = "system";
const listeners = new Set<() => void>();

function readChoice(): ThemeChoice {
	try {
		const stored = localStorage.getItem(STORAGE_KEY);
		return THEME_CHOICES.find((c) => c === stored) ?? "system";
	} catch {
		// Storage is disabled: the choice lasts as long as the page.
		return choice;
	}
}

function currentTheme(): Theme {
	if (choice !== "system") return choice;
	return window.matchMedia(DARK_QUERY).matches ? "dark" : "light";
}

function apply(): void {
	const theme = currentTheme();
	const root = document.documentElement;
	root.classList.toggle("dark", theme === "dark");
	root.dataset.theme = theme;
	for (const listener of listeners) listener();
}

export function chooseTheme(next: ThemeChoice): void {
	choice = next;
	try {
		localStorage.setItem(STORAGE_KEY, next);
	} catch {
		// As in `readChoice`.
	}
	apply();
}

/** Wear the remembered theme, and follow the system and other tabs until the
 * returned function is called. */
export function startTheme(): () => void {
	const restore = () => {
		choice = readChoice();
		apply();
	};
	const onStorage = (event: StorageEvent) => {
		// A null key is the whole storage being cleared.
		if (event.key === STORAGE_KEY || event.key === null) restore();
	};
	const system = window.matchMedia(DARK_QUERY);
	restore();
	system.addEventListener("change", apply);
	window.addEventListener("storage", onStorage);
	return () => {
		system.removeEventListener("change", apply);
		window.removeEventListener("storage", onStorage);
	};
}

function subscribe(listener: () => void): () => void {
	listeners.add(listener);
	return () => listeners.delete(listener);
}

export function useTheme(): { choice: ThemeChoice; theme: Theme } {
	return {
		choice: useSyncExternalStore(subscribe, () => choice),
		theme: useSyncExternalStore(subscribe, currentTheme),
	};
}

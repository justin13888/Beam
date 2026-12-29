import { Link, type LinkProps } from "@tanstack/react-router";
import {
	Compass,
	History,
	Home,
	Layers,
	Library,
	LogIn,
	LogOut,
	type LucideIcon,
	Menu,
	Shield,
	User,
	Users,
	X,
} from "lucide-react";
import { type KeyboardEvent, useEffect, useId, useRef, useState } from "react";
import { chooseTheme, THEME_CHOICES, useTheme } from "@/lib/theme";
import { useAuth } from "../hooks/auth";
import { Button } from "./ui/button";

export default function Header() {
	const [isOpen, setIsOpen] = useState(false);
	const { isAuthenticated, user, logout } = useAuth();
	const menuButton = useRef<HTMLButtonElement>(null);

	return (
		<>
			<header className="flex items-center justify-between border-b border-border bg-card p-4">
				<div className="flex items-center">
					<button
						ref={menuButton}
						type="button"
						onClick={() => setIsOpen(true)}
						className="mr-4 rounded-lg p-2 transition-colors hover:bg-accent"
						aria-label="Open menu"
						aria-haspopup="dialog"
						aria-expanded={isOpen}
					>
						<Menu size={24} />
					</button>
					<Link to="/" className="text-xl font-bold text-link">
						Beam
					</Link>
				</div>

				<div className="hidden items-center gap-4 md:flex">
					{isAuthenticated ? (
						<>
							<Link
								to="/profile"
								className="flex items-center gap-2 text-sm hover:underline"
							>
								<User size={16} aria-hidden />
								<span>Hello, {user?.display_name}</span>
							</Link>
							<Button variant="ghost" size="sm" onClick={() => logout()}>
								<LogOut size={18} aria-hidden />
								Logout
							</Button>
						</>
					) : (
						<Button asChild variant="outline" size="sm">
							<Link to="/login">
								<LogIn size={18} aria-hidden />
								Sign In
							</Link>
						</Button>
					)}
				</div>
			</header>

			{isOpen && (
				<Drawer
					onClose={() => {
						setIsOpen(false);
						menuButton.current?.focus();
					}}
				/>
			)}
		</>
	);
}

/**
 * The navigation, over the page. It is in the document only while it is open,
 * so nothing in it can be reached when it is not; while it is, focus starts in
 * it and stays there until it is closed.
 */
function Drawer({ onClose }: { onClose: () => void }) {
	const { isAuthenticated, user, logout } = useAuth();
	const drawer = useRef<HTMLDivElement>(null);
	const closeButton = useRef<HTMLButtonElement>(null);
	const headingId = useId();

	useEffect(() => closeButton.current?.focus(), []);

	function handleKeyDown(event: KeyboardEvent) {
		if (event.key === "Escape") {
			onClose();
			return;
		}
		if (event.key !== "Tab") return;
		const stops = drawer.current?.querySelectorAll<HTMLElement>(
			"a[href], button, select",
		);
		if (!stops?.length) return;
		const first = stops[0];
		const last = stops[stops.length - 1];
		const { activeElement } = document;
		if (
			event.shiftKey &&
			(activeElement === first || activeElement === drawer.current)
		) {
			event.preventDefault();
			last.focus();
		} else if (!event.shiftKey && activeElement === last) {
			event.preventDefault();
			first.focus();
		}
	}

	return (
		<>
			{/* A larger target for the close button, which is the way to do it by
			    keyboard and screen reader. */}
			<div
				aria-hidden
				className="fixed inset-0 z-40 bg-background/70"
				onPointerDown={onClose}
			/>
			<div
				ref={drawer}
				role="dialog"
				aria-modal="true"
				aria-labelledby={headingId}
				// Takes the focus of a click on none of its controls, which would
				// otherwise leave the drawer and its keys with it.
				tabIndex={-1}
				onKeyDown={handleKeyDown}
				className="outline-none fixed top-0 left-0 z-50 flex h-full w-80 max-w-[85vw] animate-in flex-col border-r border-border bg-card shadow-2xl slide-in-from-left motion-reduce:animate-none"
			>
				<div className="flex items-center justify-between border-b border-border p-4">
					<h2 id={headingId} className="text-xl font-bold">
						Navigation
					</h2>
					<button
						ref={closeButton}
						type="button"
						onClick={onClose}
						className="rounded-lg p-2 transition-colors hover:bg-accent"
						aria-label="Close menu"
					>
						<X size={24} />
					</button>
				</div>

				<nav aria-label="Pages" className="flex-1 overflow-y-auto p-4">
					<PageLink to="/" icon={Home} label="Home" onClick={onClose} />
					<PageLink
						to="/explore"
						icon={Compass}
						label="Explore"
						onClick={onClose}
					/>
					<PageLink
						to="/collections"
						icon={Layers}
						label="Collections"
						onClick={onClose}
					/>
					<PageLink
						to="/people"
						icon={Users}
						label="People"
						onClick={onClose}
					/>
					<PageLink
						to="/libraries"
						icon={Library}
						label="Libraries"
						onClick={onClose}
					/>
					<PageLink
						to="/history"
						icon={History}
						label="History"
						onClick={onClose}
					/>
					{user?.is_admin && (
						<PageLink
							to="/admin"
							search={{ tab: "logs" }}
							icon={Shield}
							label="Admin"
							onClick={onClose}
						/>
					)}
				</nav>

				<div className="space-y-4 border-t border-border p-4">
					<ThemePicker />
					{isAuthenticated ? (
						<>
							<PageLink
								to="/profile"
								icon={User}
								label={user?.display_name ?? "Profile"}
								onClick={onClose}
							/>
							<button
								type="button"
								onClick={() => logout()}
								className="flex w-full items-center gap-3 rounded-lg p-3 font-medium text-danger transition-colors hover:bg-danger/10"
							>
								<LogOut size={20} aria-hidden />
								Logout
							</button>
						</>
					) : (
						<Button asChild className="w-full">
							<Link to="/login" onClick={onClose}>
								Sign In
							</Link>
						</Button>
					)}
				</div>
			</div>
		</>
	);
}

function PageLink({
	icon: Icon,
	label,
	onClick,
	...link
}: Pick<LinkProps, "to" | "search"> & {
	icon: LucideIcon;
	label: string;
	onClick: () => void;
}) {
	return (
		<Link
			{...link}
			onClick={onClick}
			activeOptions={{ includeSearch: false }}
			className="mb-2 flex items-center gap-3 rounded-lg p-3 font-medium transition-colors"
			activeProps={{
				className: "bg-primary text-primary-foreground hover:bg-primary-hover",
			}}
			inactiveProps={{ className: "hover:bg-accent" }}
		>
			<Icon size={20} className="shrink-0" aria-hidden />
			<span className="truncate">{label}</span>
		</Link>
	);
}

const THEME_LABELS = {
	system: "Same as device",
	light: "Light",
	dark: "Dark",
} as const;

function ThemePicker() {
	const { choice } = useTheme();
	const id = useId();
	return (
		<div className="flex items-center justify-between gap-3 px-3 text-sm">
			<label htmlFor={id} className="font-medium">
				Theme
			</label>
			<select
				id={id}
				value={choice}
				onChange={(event) => {
					const picked = THEME_CHOICES.find((c) => c === event.target.value);
					if (picked) chooseTheme(picked);
				}}
				className="rounded-md border border-input bg-muted px-2 py-1.5"
			>
				{THEME_CHOICES.map((option) => (
					<option key={option} value={option}>
						{THEME_LABELS[option]}
					</option>
				))}
			</select>
		</div>
	);
}

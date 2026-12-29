import { useQuery } from "@tanstack/react-query";
import { createFileRoute, Link, useNavigate } from "@tanstack/react-router";
import { Link as LinkIcon } from "lucide-react";
import { useEffect } from "react";
import { toast } from "sonner";
import { ListLoading } from "@/components/ListStatus";
import { NotFoundPage } from "@/components/NotFoundPage";
import { RouteError } from "@/components/RouteError";
import { mediaQueryOptions, TitlePlayer } from "@/components/TitlePlayer";
import { Button } from "@/components/ui/button";
import { useAuth } from "@/hooks/auth";
import { usePageTitle } from "@/hooks/usePageTitle";
import {
	usePartyState,
	useWatchRoom,
	type WatchRoomSettings,
} from "@/hooks/useWatchTogether";
import { artworkSrc } from "@/lib/artwork";
import { displayTitle, posterPath } from "@/lib/mediaLabels";
import { requireSignIn } from "@/lib/routeGuards";
import type { Absence, WatchParty, WatchRoom } from "@/lib/watchTogether";

export const Route = createFileRoute("/watch/$id")({
	beforeLoad: requireSignIn,
	errorComponent: RouteError,
	component: RouteComponent,
});

function RouteComponent() {
	const { id } = Route.useParams();
	return <WatchPage key={id} roomId={id} />;
}

type Place = ReturnType<typeof useWatchRoom>;

function WatchPage({ roomId }: { roomId: string }) {
	usePageTitle("Watch together");
	const { user } = useAuth();
	const place = useWatchRoom(roomId);
	const { membership } = place;
	switch (membership.kind) {
		case "joined":
		case "ended":
			return <Room party={membership.party} place={place} />;
		case "gone":
			return (
				<NotFoundPage heading="There is nothing to join here">
					Everyone has left, or it plays something you can't watch.
				</NotFoundPage>
			);
		case "left":
			return (
				<div className="container mx-auto space-y-4 p-4">
					<h1 className="text-2xl font-bold">You left</h1>
					<Button asChild>
						<Link to="/">Go to home</Link>
					</Button>
				</div>
			);
		case "joining":
			return <ListLoading />;
		case "invited":
			// The page asks before it joins: the others see the viewer's name, and
			// a browser plays sound only for somebody who has pressed something.
			return (
				<div className="container mx-auto max-w-prose space-y-4 p-4">
					<h1 className="text-2xl font-bold">Watch together</h1>
					<p>
						You are invited to watch something at the same time as others. They
						will see your name, {user?.display_name}.
					</p>
					{membership.problem && (
						<p role="alert" className="text-danger">
							{membership.problem}
						</p>
					)}
					<Button onClick={place.join}>Join</Button>
				</div>
			);
	}
}

function Room({ party, place }: { party: WatchParty; place: Place }) {
	const navigate = useNavigate();
	const { room, absence } = usePartyState(party);
	const {
		data: media,
		error,
		isFetching,
		refetch,
	} = useQuery(mediaQueryOptions(room.media_id));
	const isEnded = place.membership.kind === "ended";
	// A room that is gone and one whose film is now hidden from this viewer are
	// answered alike. The film's own page tells them apart.
	useEffect(() => {
		if (isEnded) void refetch();
	}, [isEnded, refetch]);
	const episode =
		media?.media_type === "show"
			? media.seasons
					.flatMap((season) => season.episodes)
					.find(({ id }) => id === room.title_id)
			: undefined;
	const title = media ? displayTitle(media.title) : "";

	if (error && !media) {
		return (
			<div className="container mx-auto space-y-4 p-4">
				<p className="text-danger">{error.message}</p>
				<Button onClick={() => refetch()} disabled={isFetching}>
					Retry
				</Button>
			</div>
		);
	}
	if (media === undefined) return <ListLoading />;
	if (media === null) {
		return (
			<NotFoundPage heading="There is nothing to join here">
				Everyone has left, or it plays something you can't watch.
			</NotFoundPage>
		);
	}

	return (
		<div className="container mx-auto p-4">
			<h1 className="text-2xl font-bold break-words">{title}</h1>
			{episode && (
				<p className="text-muted-foreground">
					{episode.episode_number}. {episode.title}
				</p>
			)}
			<p role="status" className="my-3 min-h-6 text-sm">
				{isEnded
					? "This room has ended. You are watching on your own."
					: place.isConnected
						? standing(room, absence, place.isMe)
						: "The connection was lost. Trying again…"}
			</p>
			<TitlePlayer
				titleId={room.title_id}
				mediaId={room.media_id}
				title={title}
				posterUrl={artworkSrc(posterPath(media)) ?? null}
				state={
					(media.media_type === "movie" ? media : episode)?.user_state ?? null
				}
				isStateSettled
				requestedFileId={null}
				autoPlay={false}
				isEpisode={false}
				next={null}
				onPlayNext={() => {}}
				party={isEnded ? null : party}
			/>
			{isEnded ? (
				<Button variant="outline" size="sm" asChild>
					<Link to="/media/$id" params={{ id: room.media_id }}>
						Go to the title
					</Link>
				</Button>
			) : (
				<RoomPanel
					room={room}
					place={place}
					onLeave={() => {
						void place.leave();
						void navigate({ to: "/media/$id", params: { id: room.media_id } });
					}}
				/>
			)}
		</div>
	);
}

/** What the viewer would otherwise wonder about. */
function standing(
	room: WatchRoom,
	absence: Absence | null,
	isMe: Place["isMe"],
): string {
	if (absence === "paused") {
		return "You paused, and the others are still watching. Press play to catch up.";
	}
	if (absence === "blocked") return "Press play to watch with the others.";
	if (room.is_waiting) {
		const loading = room.participants.filter((p) => p.is_stalled);
		if (loading.some(isMe)) {
			return "The others are waiting while your film loads.";
		}
		return `Waiting for ${loading.map((p) => p.name).join(", ")}, whose film is loading.`;
	}
	return room.is_playing ? "Playing for everyone." : "Paused for everyone.";
}

const SELECT =
	"max-w-full rounded-md border border-border bg-muted px-3 py-1.5 text-sm text-foreground";

function RoomPanel({
	room,
	place,
	onLeave,
}: {
	room: WatchRoom;
	place: Place;
	onLeave: () => void;
}) {
	const { settings, participants } = room;
	const isHost = participants.some((p) => p.is_host && place.isMe(p));
	const change = (changes: Partial<WatchRoomSettings>) =>
		void place.setSettings({ ...settings, ...changes });

	async function copyInvitation() {
		try {
			await navigator.clipboard.writeText(window.location.href);
			toast.success(
				"Link copied. It works for anyone signed in to this server who may watch this title.",
			);
		} catch {
			toast.error("Copy this page's address to invite somebody.");
		}
	}

	return (
		<section
			aria-label="Watching together"
			className="max-w-4xl space-y-4 rounded-md border border-border p-4"
		>
			<ul aria-label="People" className="flex flex-wrap gap-2 text-sm">
				{participants.map((participant) => {
					const notes = [
						place.isMe(participant) && "you",
						participant.is_host && "host",
						!participant.is_connected && "not connected",
						participant.is_stalled && "loading",
					].filter(Boolean);
					return (
						<li
							key={participant.id}
							className="rounded-full border border-border bg-muted px-3 py-1"
						>
							{participant.name}
							{notes.length > 0 && ` (${notes.join(", ")})`}
						</li>
					);
				})}
			</ul>
			{isHost ? (
				<div className="flex flex-wrap gap-4 text-sm">
					<label className="flex items-center gap-2">
						Who can pause and seek
						<select
							value={settings.controls}
							onChange={(e) =>
								change({
									controls: e.target.value as WatchRoomSettings["controls"],
								})
							}
							className={SELECT}
						>
							<option value="everyone">Everyone</option>
							<option value="host">Only me</option>
						</select>
					</label>
					<label className="flex items-center gap-2">
						When somebody's film stops to load
						<select
							value={settings.on_stall}
							onChange={(e) =>
								change({
									on_stall: e.target.value as WatchRoomSettings["on_stall"],
								})
							}
							className={SELECT}
						>
							<option value="wait">Wait for them</option>
							<option value="carry_on">Carry on</option>
						</select>
					</label>
				</div>
			) : (
				settings.controls === "host" && (
					<p className="text-sm text-muted-foreground">
						Only the host can pause and seek for everyone.
					</p>
				)
			)}
			<div className="flex flex-wrap gap-2">
				<Button variant="outline" size="sm" onClick={copyInvitation}>
					<LinkIcon aria-hidden />
					Copy invitation link
				</Button>
				<Button variant="outline" size="sm" onClick={onLeave}>
					Leave
				</Button>
			</div>
		</section>
	);
}

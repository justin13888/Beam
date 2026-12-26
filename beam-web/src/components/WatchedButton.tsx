import { CircleCheck, CircleDashed } from "lucide-react";
import { Button } from "@/components/ui/button";

/** Marks something watched, or unwatched once it is. The icon says which it
 * is now; the label says what pressing it does. */
export function WatchedButton({
	isWatched,
	subject,
	isIconOnly = false,
	disabled,
	onToggle,
}: {
	isWatched: boolean;
	/** What is marked, where the page does not make it plain: `episode 3`. */
	subject?: string;
	isIconOnly?: boolean;
	disabled: boolean;
	onToggle: (watched: boolean) => void;
}) {
	const label = ["Mark", subject, isWatched ? "unwatched" : "watched"]
		.filter(Boolean)
		.join(" ");
	const Icon = isWatched ? CircleCheck : CircleDashed;
	return (
		<Button
			variant={isIconOnly ? "ghost" : "outline"}
			size={isIconOnly ? "icon" : "sm"}
			aria-label={label}
			title={label}
			disabled={disabled}
			onClick={() => onToggle(!isWatched)}
		>
			<Icon className={isWatched ? "text-success" : undefined} aria-hidden />
			{!isIconOnly && label}
		</Button>
	);
}

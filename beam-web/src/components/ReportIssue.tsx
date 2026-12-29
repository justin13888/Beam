import { useMutation } from "@tanstack/react-query";
import { Flag } from "lucide-react";
import { type FormEvent, useId, useState } from "react";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";
import { REPORT_REASONS } from "@/lib/titleReports";

type TitleReportReason = components["schemas"]["TitleReportReason"];

/** The longest note the server takes, in characters. */
const NOTE_MAX_CHARS = 1000;

/** Lets a viewer tell the administrators something is wrong with a title. */
export function ReportIssue({ mediaId }: { mediaId: string }) {
	const noteId = useId();
	const [isOpen, setIsOpen] = useState(false);
	const [reason, setReason] = useState<TitleReportReason>("wrong_title");
	const [note, setNote] = useState("");

	const report = useMutation({
		mutationFn: async () => {
			const { error, response } = await apiClient.POST(
				"/v1/media/{id}/reports",
				{
					params: { path: { id: mediaId } },
					body: { reason, note: note.trim() || null },
					credentials: "include",
				},
			);
			if (error || !response.ok) throw apiError(error, "Try again shortly");
		},
		onSuccess: () => {
			toast.success("Reported to the administrators");
			setIsOpen(false);
			setNote("");
		},
		onError: (err) =>
			toast.error(`The report could not be sent: ${err.message}`),
	});

	const handleSubmit = (event: FormEvent) => {
		event.preventDefault();
		report.mutate();
	};

	return (
		<>
			<Button
				variant="outline"
				size="sm"
				aria-expanded={isOpen}
				onClick={() => setIsOpen(!isOpen)}
			>
				<Flag aria-hidden />
				Report issue
			</Button>
			{isOpen && (
				<form
					aria-label="Report issue"
					onSubmit={handleSubmit}
					className="w-full max-w-prose space-y-4 rounded-xl border border-border bg-card p-5"
				>
					<fieldset className="space-y-2">
						<legend className="mb-2 text-sm font-medium">What is wrong?</legend>
						{(Object.keys(REPORT_REASONS) as TitleReportReason[]).map(
							(value) => (
								<label key={value} className="flex items-center gap-2 text-sm">
									<input
										type="radio"
										name="reason"
										checked={value === reason}
										onChange={() => setReason(value)}
									/>
									{REPORT_REASONS[value]}
								</label>
							),
						)}
					</fieldset>
					<div className="space-y-2">
						<Label htmlFor={noteId}>More about it (optional)</Label>
						<Textarea
							id={noteId}
							value={note}
							maxLength={NOTE_MAX_CHARS}
							onChange={(event) => setNote(event.target.value)}
						/>
					</div>
					<div className="flex gap-2">
						<Button type="submit" size="sm" disabled={report.isPending}>
							Send report
						</Button>
						<Button
							type="button"
							variant="outline"
							size="sm"
							onClick={() => setIsOpen(false)}
						>
							Cancel
						</Button>
					</div>
				</form>
			)}
		</>
	);
}

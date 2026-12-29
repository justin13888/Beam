import type { components } from "@/api.gen";

type TitleReportReason = components["schemas"]["TitleReportReason"];

/** What a viewer may report of a title, in the order it is offered. */
export const REPORT_REASONS: Record<TitleReportReason, string> = {
	wrong_title: "Wrong title",
	wrong_details: "Wrong poster, description or episode",
	playback_problem: "Does not play properly",
	audio_or_subtitles: "Audio or subtitles",
	other: "Something else",
};

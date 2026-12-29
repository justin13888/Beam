import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertCircle, ArrowLeft, Search } from "lucide-react";
import { type FormEvent, useId, useState } from "react";
import { toast } from "sonner";
import type { components } from "@/api.gen";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { readAgain } from "@/hooks/useAdminEventStream";
import { apiClient } from "@/lib/apiClient";
import { apiError } from "@/lib/problem";
import {
	ENRICHMENT_KEY,
	FIELD_LABELS,
	KIND_LABELS,
	lockableFields,
	matchSummary,
	percent,
	STATUS_LABELS,
	titleKey,
	titleWithYear,
} from "./enrichment";
import { SourceFiles } from "./SourceFiles";
import { cardClass } from "./shared";

type MediaEnrichment = components["schemas"]["MediaEnrichment"];
type MatchCandidate = components["schemas"]["MatchCandidate"];
type MetadataField = components["schemas"]["MetadataField"];

/** One title's match and field locks, for an administrator to correct. */
export function TitleMetadata({
	mediaId,
	onBack,
}: {
	mediaId: string;
	onBack: () => void;
}) {
	const { data, error, refetch } = useQuery({
		queryKey: titleKey(mediaId),
		queryFn: async () => {
			const { data, error } = await apiClient.GET(
				"/v1/admin/media/{id}/enrichment",
				{ params: { path: { id: mediaId } }, credentials: "include" },
			);
			if (error) throw apiError(error, "Failed to load the title");
			return data;
		},
	});

	return (
		<div className="space-y-6">
			<button
				type="button"
				onClick={onBack}
				className="inline-flex items-center gap-1.5 text-sm text-muted-foreground hover:text-link transition-colors"
			>
				<ArrowLeft size={14} />
				Back to titles
			</button>
			{data ? (
				<>
					<TitleStatus title={data} />
					<FixMatch title={data} />
					<FieldLocks title={data} />
				</>
			) : error ? (
				<div className={`${cardClass} text-center`}>
					<AlertCircle className="mx-auto text-danger mb-3" size={32} />
					<p className="text-danger font-medium">{error.message}</p>
					<Button
						variant="outline"
						size="sm"
						onClick={() => refetch()}
						className="mt-4 border-border text-foreground hover:bg-accent"
					>
						Retry
					</Button>
				</div>
			) : (
				<div className="px-6 py-12 text-center text-muted-foreground">
					Loading title...
				</div>
			)}
		</div>
	);
}

/** Show the title as a change to it was answered, and list it afresh. */
function useShowChanged(mediaId: string) {
	const queryClient = useQueryClient();
	return async (changed?: MediaEnrichment) => {
		if (changed) queryClient.setQueryData(titleKey(mediaId), changed);
		await readAgain(queryClient, ENRICHMENT_KEY);
	};
}

function TitleStatus({ title }: { title: MediaEnrichment }) {
	const showChanged = useShowChanged(title.media_id);
	const clearMatch = useMutation({
		mutationFn: async () => {
			const { error, response } = await apiClient.DELETE(
				"/v1/admin/media/{id}/match",
				{ params: { path: { id: title.media_id } }, credentials: "include" },
			);
			if (error || !response.ok) throw apiError(error, "Try again shortly");
		},
		onSuccess: () => {
			toast.success("Fixed match cleared");
			return showChanged();
		},
		onError: (err) =>
			toast.error(`The match could not be cleared: ${err.message}`),
	});

	const match = matchSummary(title);
	return (
		<section aria-label="Title" className={cardClass}>
			<p className="text-xs text-muted-foreground">
				{KIND_LABELS[title.kind]} · {STATUS_LABELS[title.status]}
			</p>
			<h2 className="text-2xl font-bold text-foreground mt-1">
				{titleWithYear(title)}
			</h2>
			<p className="text-sm text-muted-foreground mt-1">
				{match ?? "Matched to nothing"}
			</p>
			{title.last_error && (
				<p className="text-sm text-danger mt-1">{title.last_error}</p>
			)}
			{title.file_count !== undefined && (
				<>
					<h3 className="mt-4 text-sm font-semibold text-foreground">
						{title.file_count === 1 ? "1 file" : `${title.file_count} files`}
					</h3>
					<div className="max-h-64 overflow-y-auto">
						<SourceFiles title={title} />
					</div>
				</>
			)}
			{title.pin_source === "admin" && (
				<Button
					variant="outline"
					size="sm"
					onClick={() => clearMatch.mutate()}
					disabled={clearMatch.isPending}
					className="mt-4 border-border text-foreground hover:bg-accent"
				>
					Clear fixed match
				</Button>
			)}
		</section>
	);
}

/** Why a search answered nothing, where the server's words do not say. */
function searchFailure(error: unknown): Error {
	const failure = apiError(error, "The match search failed");
	return failure.status === 502
		? new Error("The metadata provider did not answer. Try again shortly.")
		: failure;
}

function FixMatch({ title }: { title: MediaEnrichment }) {
	const queryId = useId();
	const yearId = useId();
	const [query, setQuery] = useState("");
	const [year, setYear] = useState("");
	const showChanged = useShowChanged(title.media_id);

	const search = useMutation({
		mutationFn: async () => {
			const { data, error } = await apiClient.GET(
				"/v1/admin/media/{id}/match-candidates",
				{
					params: {
						path: { id: title.media_id },
						// Left out, each falls back to the title's own.
						query: {
							query: query.trim() || undefined,
							year: year ? Number(year) : undefined,
						},
					},
					credentials: "include",
				},
			);
			if (error) throw searchFailure(error);
			return data.items;
		},
	});

	const fixMatch = useMutation({
		mutationFn: async (candidate: MatchCandidate) => {
			const { data, error } = await apiClient.POST(
				"/v1/admin/media/{id}/match",
				{
					params: { path: { id: title.media_id } },
					body: { external_ref: candidate.external_ref },
					credentials: "include",
				},
			);
			if (error) throw apiError(error, "Try again shortly");
			return data;
		},
		onSuccess: (changed, candidate) => {
			toast.success(
				`Matched to ${candidate.title}. Its metadata is being fetched.`,
			);
			search.reset();
			return showChanged(changed);
		},
		onError: (err) =>
			toast.error(`The match could not be fixed: ${err.message}`),
	});

	const handleSearch = (event: FormEvent) => {
		event.preventDefault();
		search.mutate();
	};

	const handlePick = (candidate: MatchCandidate) => {
		// Fixing a match replaces the title's metadata with the candidate's.
		if (
			confirm(
				`Match to "${titleWithYear(candidate)}"? Beam fetches ${candidate.external_ref} for this title and keeps that match until it is cleared.`,
			)
		) {
			fixMatch.mutate(candidate);
		}
	};

	return (
		<section aria-label="Fix match" className={cardClass}>
			<h3 className="text-lg font-semibold text-foreground mb-4">Fix match</h3>
			<form
				onSubmit={handleSearch}
				className="flex flex-col sm:flex-row gap-4 sm:items-end"
			>
				<div className="flex-1 space-y-2">
					<Label htmlFor={queryId} className="text-foreground">
						Search for
					</Label>
					<Input
						id={queryId}
						value={query}
						onChange={(event) => setQuery(event.target.value)}
						placeholder={title.title}
						className="bg-card border-border text-foreground placeholder:text-muted-foreground focus:border-ring"
					/>
				</div>
				<div className="sm:w-28 space-y-2">
					<Label htmlFor={yearId} className="text-foreground">
						Year
					</Label>
					<Input
						id={yearId}
						inputMode="numeric"
						value={year}
						onChange={(event) =>
							setYear(event.target.value.replace(/\D/g, "").slice(0, 4))
						}
						placeholder={title.year?.toString()}
						className="bg-card border-border text-foreground placeholder:text-muted-foreground focus:border-ring"
					/>
				</div>
				<Button
					type="submit"
					disabled={search.isPending}
					className="bg-primary hover:bg-primary-hover text-primary-foreground"
				>
					<Search size={16} className="mr-2" />
					{search.isPending ? "Searching..." : "Search"}
				</Button>
			</form>

			{search.error && (
				<p className="text-sm text-danger mt-4">{search.error.message}</p>
			)}
			{search.data?.length === 0 && (
				<p className="text-sm text-muted-foreground mt-4">
					No candidates. Try other words or a year.
				</p>
			)}
			{search.data && search.data.length > 0 && (
				<ul className="mt-4 divide-y divide-border">
					{search.data.map((candidate) => (
						<li
							key={candidate.external_ref}
							className="py-3 flex items-center gap-4"
						>
							<div className="flex-1 min-w-0">
								<p className="text-foreground font-medium">
									{titleWithYear(candidate)}
								</p>
								<p className="text-xs text-muted-foreground mt-0.5">
									{candidate.external_ref}
									{candidate.original_title &&
										candidate.original_title !== candidate.title &&
										` · ${candidate.original_title}`}{" "}
									· {percent(candidate.score)} match
								</p>
							</div>
							<Button
								variant="outline"
								size="sm"
								aria-label={`Pick ${titleWithYear(candidate)}`}
								onClick={() => handlePick(candidate)}
								disabled={fixMatch.isPending}
								className="border-border text-foreground hover:bg-accent"
							>
								Pick
							</Button>
						</li>
					))}
				</ul>
			)}
		</section>
	);
}

function FieldLocks({ title }: { title: MediaEnrichment }) {
	const showChanged = useShowChanged(title.media_id);
	// The locks as ticked and not yet saved. `null` until one is touched, so a
	// title read again meanwhile shows the server's.
	const [ticked, setTicked] = useState<ReadonlySet<MetadataField> | null>(null);
	const saved = new Set(title.locked_fields);
	const locks = ticked ?? saved;
	const fields = lockableFields(title.kind);
	const isUnsaved = fields.some(
		(field) => locks.has(field) !== saved.has(field),
	);

	const save = useMutation({
		mutationFn: async () => {
			const { data, error } = await apiClient.PUT(
				"/v1/admin/media/{id}/enrichment/locks",
				{
					params: { path: { id: title.media_id } },
					body: { locked_fields: fields.filter((field) => locks.has(field)) },
					credentials: "include",
				},
			);
			if (error) throw apiError(error, "Try again shortly");
			return data;
		},
		onSuccess: async (changed) => {
			toast.success("Locks saved");
			const shown = showChanged(changed);
			setTicked(null);
			await shown;
		},
		onError: (err) =>
			toast.error(`The locks could not be saved: ${err.message}`),
	});

	const toggle = (field: MetadataField) => {
		const next = new Set(locks);
		if (!next.delete(field)) next.add(field);
		setTicked(next);
	};

	return (
		<fieldset className={cardClass} disabled={save.isPending}>
			<legend className="sr-only">Locked fields</legend>
			<div className="flex items-center justify-between mb-1">
				<h3 className="text-lg font-semibold text-foreground">Locked fields</h3>
				<Button
					size="sm"
					onClick={() => save.mutate()}
					disabled={!isUnsaved || save.isPending}
					className="bg-primary hover:bg-primary-hover text-primary-foreground"
				>
					Save locks
				</Button>
			</div>
			<p className="text-sm text-muted-foreground mb-4">
				A locked field keeps its value when the title's metadata is fetched.
			</p>
			<div className="grid grid-cols-2 sm:grid-cols-3 gap-3">
				{fields.map((field) => (
					<label
						key={field}
						className="flex items-center gap-2 text-sm text-foreground"
					>
						<input
							type="checkbox"
							aria-label={`Lock ${FIELD_LABELS[field]}`}
							checked={locks.has(field)}
							onChange={() => toggle(field)}
							className="h-4 w-4 accent-primary"
						/>
						{FIELD_LABELS[field]}
					</label>
				))}
			</div>
		</fieldset>
	);
}

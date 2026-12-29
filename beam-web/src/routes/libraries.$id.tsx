import { useQuery } from "@tanstack/react-query";
import { createFileRoute, Link, useNavigate } from "@tanstack/react-router";
import {
	AlertTriangle,
	ArrowLeft,
	CheckCircle2,
	ChevronDown,
	ChevronUp,
	CircleDot,
	Clock,
	FileQuestion,
	FileVideo,
	Film,
	Filter,
	HardDrive,
	Hourglass,
	RefreshCw,
	Scan,
	Search,
	Tv,
} from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import type { components } from "@/api.gen";
import { useLibraryScans, useStartScan } from "@/components/admin/libraryScans";
import { ScanBadge, ScanReport } from "@/components/admin/ScanStatus";
import { formatTimeAgo } from "@/components/admin/shared";
import {
	parseTitleSearch,
	TitleBrowser,
	type TitleNavigate,
	type TitleSearch,
} from "@/components/TitleBrowser";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useAuth } from "@/hooks/auth";
import { usePageTitle } from "@/hooks/usePageTitle";
import { apiClient } from "@/lib/apiClient";
import { isUnderWay } from "@/lib/libraryScan";
import { apiError } from "@/lib/problem";
import { requireSignIn } from "@/lib/routeGuards";
import { RouteError } from "../components/RouteError";

type LibraryFile = components["schemas"]["LibraryFile"];
type FileIndexStatus = components["schemas"]["FileIndexStatus"];
type FileContentType = components["schemas"]["FileContentType"];

export const Route = createFileRoute("/libraries/$id")({
	validateSearch: parseTitleSearch,
	beforeLoad: requireSignIn,
	errorComponent: RouteError,
	component: RouteComponent,
});

function RouteComponent() {
	const { id } = Route.useParams();
	const search = Route.useSearch();
	const navigate = useNavigate({ from: Route.fullPath });
	return (
		<LibraryDetailPage
			libraryId={id}
			search={search}
			navigate={(opts) =>
				navigate({ search: opts.search, replace: opts.replace })
			}
		/>
	);
}

function formatFileSize(bytes: number): string {
	if (bytes === 0) return "0 B";
	const k = 1024;
	const sizes = ["B", "KB", "MB", "GB", "TB"];
	const i = Math.floor(Math.log(bytes) / Math.log(k));
	return `${Number.parseFloat((bytes / k ** i).toFixed(1))} ${sizes[i]}`;
}

/** The least time between two reads of the files as a scan reports progress. */
const SCANNING_REFETCH_MS = 5_000;

type SortField = "path" | "sizeBytes" | "status" | "contentType" | "updatedAt";
type SortDirection = "asc" | "desc";

function StatusIcon({ status }: { status: FileIndexStatus }) {
	switch (status) {
		case "known":
			return <CheckCircle2 size={16} className="text-success" />;
		case "changed":
			return <AlertTriangle size={16} className="text-warning" />;
		case "unknown":
			return <CircleDot size={16} className="text-muted-foreground" />;
		case "queued":
			return <Hourglass size={16} className="text-info" />;
	}
}

function StatusBadge({ status }: { status: FileIndexStatus }) {
	const styles: Record<FileIndexStatus, string> = {
		known: "bg-success/10 text-success border-success/40",
		changed: "bg-warning/10 text-warning border-warning/40",
		unknown: "bg-muted text-muted-foreground border-border",
		queued: "bg-info/10 text-info border-info/40",
	};

	const labels: Record<FileIndexStatus, string> = {
		known: "Indexed",
		changed: "Changed",
		unknown: "Unknown",
		queued: "Queued",
	};

	return (
		<span
			className={`inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-xs font-medium border ${styles[status]}`}
		>
			<StatusIcon status={status} />
			{labels[status]}
		</span>
	);
}

function ContentTypeBadge({ contentType }: { contentType: FileContentType }) {
	switch (contentType) {
		case "movie":
			return (
				<span className="inline-flex items-center gap-1 text-xs text-info">
					<Film size={12} />
					Movie
				</span>
			);
		case "episode":
			return (
				<span className="inline-flex items-center gap-1 text-xs text-info">
					<Tv size={12} />
					Episode
				</span>
			);
		case "unclassified":
			return (
				<span className="inline-flex items-center gap-1 text-xs text-muted-foreground">
					<FileQuestion size={12} />
					Unclassified
				</span>
			);
	}
}

function SortHeader({
	label,
	field,
	currentField,
	currentDirection,
	onSort,
}: {
	label: string;
	field: SortField;
	currentField: SortField;
	currentDirection: SortDirection;
	onSort: (field: SortField) => void;
}) {
	const active = currentField === field;
	return (
		<button
			type="button"
			onClick={() => onSort(field)}
			className={`flex items-center gap-1 text-xs font-medium uppercase tracking-wider hover:text-foreground transition-colors ${active ? "text-link" : "text-muted-foreground"}`}
		>
			{label}
			{active &&
				(currentDirection === "asc" ? (
					<ChevronUp size={12} />
				) : (
					<ChevronDown size={12} />
				))}
		</button>
	);
}

/** One library: its titles to browse, and below them its files and scans. */
function LibraryDetailPage({
	libraryId: id,
	search,
	navigate,
}: {
	libraryId: string;
	search: TitleSearch;
	navigate: TitleNavigate;
}) {
	const { isAuthenticated, user } = useAuth();
	const isAdmin = user?.is_admin ?? false;

	const {
		data: library,
		isLoading: libraryLoading,
		error: libraryError,
		refetch: refetchLibrary,
	} = useQuery({
		queryKey: ["library", id],
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/libraries/{id}", {
				params: { path: { id } },
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load library");
			return data;
		},
		enabled: isAuthenticated,
	});

	const scan = useLibraryScans([id]).get(id);
	const isScanning = isUnderWay(scan);

	const {
		data: filesData,
		isLoading: filesLoading,
		error: filesError,
		refetch: refetchFiles,
		isFetching: filesFetching,
		dataUpdatedAt: filesReadAt,
	} = useQuery({
		queryKey: ["library", id, "files"],
		// The page filters, sorts and totals the whole library client-side, so
		// it walks every page of the connection (`first` at its 500 maximum).
		queryFn: async () => {
			const all: LibraryFile[] = [];
			let after: string | undefined;
			for (;;) {
				const { data, error } = await apiClient.GET(
					"/v1/libraries/{id}/files",
					{
						params: { path: { id }, query: { first: 500, after } },
						credentials: "include",
					},
				);
				if (error) throw apiError(error, "Failed to load library files");
				const page = data;
				all.push(...page.items);
				const next = page.page_info.end_cursor;
				if (!page.page_info.has_next_page || !next) return all;
				after = next;
			}
		},
		enabled: isAuthenticated,
	});

	// A scan lists every file it found as queued, then indexes them one by one.
	// Its first count of them reads the list again at once; each later report,
	// only when the list is no longer fresh.
	const reported = isScanning ? scan : null;
	const total = reported?.progress.total_count ?? null;
	const processed = reported?.progress.processed_count ?? 0;
	const listed = useRef<string | null>(null);
	const reads = useRef({ filesFetching, filesReadAt });
	reads.current = { filesFetching, filesReadAt };
	const scanId = reported?.id;
	// biome-ignore lint/correctness/useExhaustiveDependencies: `processed` is what a new report changes
	useEffect(() => {
		if (!scanId || total === null) return;
		const { filesFetching, filesReadAt } = reads.current;
		const stale =
			!filesFetching && Date.now() - filesReadAt >= SCANNING_REFETCH_MS;
		if (listed.current === scanId && !stale) return;
		listed.current = scanId;
		refetchFiles();
	}, [scanId, total, processed, refetchFiles]);

	usePageTitle(library?.name ?? "Library");

	const loading = libraryLoading || filesLoading;
	const error = libraryError ?? filesError;
	const refetch = () => {
		refetchLibrary();
		refetchFiles();
	};

	const scanLibraryMutation = useStartScan();

	const [scanning, setScanning] = useState(false);
	const [scanError, setScanError] = useState<string | null>(null);
	const [alreadyScanning, setAlreadyScanning] = useState(false);
	const [searchQuery, setSearchQuery] = useState("");
	const [statusFilter, setStatusFilter] = useState<FileIndexStatus | "all">(
		"all",
	);
	const [sortField, setSortField] = useState<SortField>("path");
	const [sortDirection, setSortDirection] = useState<SortDirection>("asc");

	const handleScan = async () => {
		setScanError(null);
		setAlreadyScanning(false);
		setScanning(true);
		try {
			const outcome = await scanLibraryMutation.mutateAsync(id);
			setAlreadyScanning(outcome === "already-running");
		} catch (err) {
			setScanError(err instanceof Error ? err.message : "Scan failed");
		} finally {
			setScanning(false);
		}
	};

	const handleSort = (field: SortField) => {
		if (sortField === field) {
			setSortDirection((d) => (d === "asc" ? "desc" : "asc"));
		} else {
			setSortField(field);
			setSortDirection("asc");
		}
	};

	const files = filesData ?? [];

	// Filter and sort files
	const filteredFiles = useMemo(() => {
		let result = [...files];

		// Search filter
		if (searchQuery) {
			const q = searchQuery.toLowerCase();
			result = result.filter(
				(f) =>
					f.path.toLowerCase().includes(q) ||
					f.mime_type?.toLowerCase().includes(q) ||
					f.container_format?.toLowerCase().includes(q),
			);
		}

		// Status filter
		if (statusFilter !== "all") {
			result = result.filter((f) => f.status === statusFilter);
		}

		// Sort
		result.sort((a, b) => {
			let cmp = 0;
			switch (sortField) {
				case "path":
					cmp = a.path.localeCompare(b.path);
					break;
				case "sizeBytes":
					cmp = a.size_bytes - b.size_bytes;
					break;
				case "status":
					cmp = a.status.localeCompare(b.status);
					break;
				case "contentType":
					cmp = a.content_type.localeCompare(b.content_type);
					break;
				case "updatedAt":
					cmp =
						new Date(a.updated_at).getTime() - new Date(b.updated_at).getTime();
					break;
			}
			return sortDirection === "asc" ? cmp : -cmp;
		});

		return result;
	}, [files, searchQuery, statusFilter, sortField, sortDirection]);

	// Stats
	const stats = useMemo(() => {
		const known = files.filter((f) => f.status === "known").length;
		const changed = files.filter((f) => f.status === "changed").length;
		const unknown = files.filter((f) => f.status === "unknown").length;
		const queued = files.filter((f) => f.status === "queued").length;
		const totalSize = files.reduce((sum, f) => sum + f.size_bytes, 0);
		return { known, changed, unknown, queued, totalSize };
	}, [files]);

	return (
		<div className="min-h-screen">
			<div className="max-w-7xl mx-auto px-4 py-8 sm:px-6">
				{/* Breadcrumb & Header — always visible */}
				<div className="mb-6">
					<Link
						to="/libraries"
						className="inline-flex items-center gap-1.5 text-sm text-muted-foreground hover:text-link transition-colors mb-4"
					>
						<ArrowLeft size={14} />
						Back to Libraries
					</Link>
					<div className="flex flex-wrap items-start justify-between gap-4">
						<div className="min-w-0">
							{loading ? (
								<div className="h-9 w-48 bg-accent rounded animate-pulse" />
							) : (
								<h1 className="text-3xl font-bold break-words text-foreground">
									{library?.name ?? (error ? "Library" : "Library not found")}
								</h1>
							)}
							{!loading && !error && library?.description && (
								<p className="text-muted-foreground mt-1">
									{library.description}
								</p>
							)}
						</div>
						<div className="flex flex-col items-end gap-2">
							<div className="flex flex-wrap gap-3">
								<Button
									onClick={() => refetch()}
									variant="outline"
									className="border-border text-foreground hover:bg-accent hover:text-foreground"
								>
									<RefreshCw size={16} className="mr-2" />
									Refresh
								</Button>
								{isAdmin && (
									<Button
										onClick={handleScan}
										disabled={
											scanning || isScanning || loading || !!error || !library
										}
										className="bg-primary hover:bg-primary-hover text-primary-foreground"
									>
										{scanning || isScanning ? (
											<RefreshCw size={16} className="animate-spin mr-2" />
										) : (
											<Scan size={16} className="mr-2" />
										)}
										{scanning || isScanning ? "Scanning..." : "Scan Library"}
									</Button>
								)}
							</div>
							{scanError && (
								<p className="text-danger text-sm">
									Could not start a scan: {scanError}
								</p>
							)}
							{alreadyScanning && (isScanning || !scan) && (
								<output className="text-muted-foreground text-sm">
									This library is already being scanned.
								</output>
							)}
						</div>
					</div>
				</div>

				{/* The library's titles. Independent of the file list below: a
				    library's files load page by page, and browsing need not wait. */}
				{library && (
					<section aria-label="Titles" className="mb-10">
						<TitleBrowser
							// Another library starts from its own search, not this one's.
							key={id}
							search={search}
							navigate={navigate}
							libraryId={id}
							emptyMessage={
								isAdmin
									? "No titles in this library yet. Scan it to index its files."
									: "No titles in this library yet."
							}
						/>
					</section>
				)}

				{library && (
					<h2 className="mb-4 text-xl font-semibold text-foreground">Files</h2>
				)}

				{/* Body — conditional on loading/error/not-found */}
				{loading ? (
					<>
						{/* Skeleton stats cards */}
						<div className="grid grid-cols-2 md:grid-cols-5 gap-4 mb-8">
							{[...Array(5)].map((_, i) => (
								<div
									// biome-ignore lint/suspicious/noArrayIndexKey: skeleton placeholders have no identity
									key={i}
									className="rounded-xl bg-card border border-border p-4 animate-pulse"
								>
									<div className="h-4 bg-accent rounded mb-3 w-24" />
									<div className="h-8 bg-accent rounded w-12" />
								</div>
							))}
						</div>
						{/* Skeleton table */}
						<div className="rounded-xl border border-border overflow-hidden animate-pulse">
							<div className="h-10 bg-card border-b border-border" />
							{[...Array(5)].map((_, i) => (
								<div
									// biome-ignore lint/suspicious/noArrayIndexKey: skeleton placeholders have no identity
									key={i}
									className="h-12 border-b border-border bg-card"
								/>
							))}
						</div>
					</>
				) : error ? (
					<div className="text-center py-12 space-y-4">
						<p className="text-danger text-lg">Error: {error.message}</p>
						<Button
							onClick={() => refetch()}
							variant="outline"
							className="border-border text-foreground hover:bg-accent"
						>
							Retry
						</Button>
					</div>
				) : !library ? (
					<div className="text-center py-12">
						<p className="text-muted-foreground text-lg">Library not found</p>
					</div>
				) : (
					<>
						{/* Stats Cards */}
						<div className="grid grid-cols-2 md:grid-cols-5 gap-4 mb-8">
							<div className="rounded-xl bg-card border border-border p-4">
								<div className="flex items-center gap-2 text-muted-foreground text-sm mb-1">
									<FileVideo size={14} />
									Total Files
								</div>
								<div className="text-2xl font-bold text-foreground">
									{files.length}
								</div>
							</div>
							<div className="rounded-xl bg-card border border-border p-4">
								<div className="flex items-center gap-2 text-success text-sm mb-1">
									<CheckCircle2 size={14} />
									Indexed
								</div>
								<div className="text-2xl font-bold text-foreground">
									{stats.known}
								</div>
							</div>
							<div className="rounded-xl bg-card border border-border p-4">
								<div className="flex items-center gap-2 text-info text-sm mb-1">
									<Hourglass size={14} />
									Queued
								</div>
								<div className="text-2xl font-bold text-foreground">
									{stats.queued}
								</div>
							</div>
							<div className="rounded-xl bg-card border border-border p-4">
								<div className="flex items-center gap-2 text-warning text-sm mb-1">
									<AlertTriangle size={14} />
									Changed / Unknown
								</div>
								<div className="text-2xl font-bold text-foreground">
									{stats.changed + stats.unknown}
								</div>
							</div>
							<div className="rounded-xl bg-card border border-border p-4">
								<div className="flex items-center gap-2 text-muted-foreground text-sm mb-1">
									<HardDrive size={14} />
									Total Size
								</div>
								<div className="text-2xl font-bold text-foreground">
									{formatFileSize(stats.totalSize)}
								</div>
							</div>
						</div>

						{/* Scan Info */}
						{isAdmin && (
							<div className="mb-4 max-w-xl space-y-2 px-1">
								<ScanBadge library={library} scan={scan} />
								{scan && <ScanReport scan={scan} />}
							</div>
						)}
						{isAdmin && library.last_scan_finished_at && (
							<div className="flex items-center gap-4 text-sm text-muted-foreground mb-6 px-1">
								<span className="flex items-center gap-1.5">
									<Clock size={14} />
									Last scanned {formatTimeAgo(library.last_scan_finished_at)}
								</span>
								{library.last_scan_file_count != null && (
									<span>• {library.last_scan_file_count} files processed</span>
								)}
							</div>
						)}

						{/* Search & Filter Bar */}
						<div className="flex flex-col sm:flex-row gap-3 mb-6">
							<div className="relative flex-1">
								<Search
									size={16}
									className="absolute left-3 top-1/2 -translate-y-1/2 text-muted-foreground"
								/>
								<Input
									aria-label="Search files"
									placeholder="Search files by path, type, or format..."
									value={searchQuery}
									onChange={(e) => setSearchQuery(e.target.value)}
									className="pl-10 bg-card border-border text-foreground placeholder:text-muted-foreground focus:border-ring"
								/>
							</div>
							<div className="flex items-center gap-2">
								<Filter
									size={16}
									className="text-muted-foreground"
									aria-hidden
								/>
								<fieldset
									aria-label="File status"
									className="flex rounded-lg border border-border overflow-hidden"
								>
									{(
										[
											{ label: "All", value: "all" },
											{ label: "Indexed", value: "known" },
											{ label: "Queued", value: "queued" },
											{ label: "Changed", value: "changed" },
											{ label: "Unknown", value: "unknown" },
										] as const
									).map((opt) => (
										<button
											key={opt.value}
											type="button"
											aria-pressed={statusFilter === opt.value}
											onClick={() => setStatusFilter(opt.value)}
											className={`px-3 py-1.5 text-xs font-medium transition-colors ${
												statusFilter === opt.value
													? "bg-primary text-primary-foreground"
													: "bg-card text-muted-foreground hover:bg-accent hover:text-foreground"
											}`}
										>
											{opt.label}
										</button>
									))}
								</fieldset>
							</div>
						</div>

						{/* File Table */}
						{filteredFiles.length === 0 ? (
							<div className="text-center py-16 rounded-xl border border-dashed border-border bg-card">
								<FileQuestion
									className="mx-auto text-muted-foreground mb-4"
									size={48}
								/>
								<h3 className="text-lg font-semibold text-muted-foreground mb-2">
									{files.length === 0
										? "No files indexed"
										: "No files match your filters"}
								</h3>
								<p className="text-muted-foreground">
									{files.length > 0
										? "Try adjusting your search or filter criteria."
										: isAdmin
											? "Run a scan to index files in this library."
											: "Nothing has been added to this library yet."}
								</p>
							</div>
						) : (
							<div className="rounded-xl border border-border overflow-x-auto">
								{/* Wider than a phone, so it scrolls sideways there. */}
								<div className="min-w-2xl">
									{/* Table Header */}
									<div className="grid grid-cols-[1fr_100px_80px_100px_100px] gap-4 px-5 py-3 bg-card border-b border-border">
										<SortHeader
											label="File Path"
											field="path"
											currentField={sortField}
											currentDirection={sortDirection}
											onSort={handleSort}
										/>
										<SortHeader
											label="Size"
											field="sizeBytes"
											currentField={sortField}
											currentDirection={sortDirection}
											onSort={handleSort}
										/>
										<SortHeader
											label="Status"
											field="status"
											currentField={sortField}
											currentDirection={sortDirection}
											onSort={handleSort}
										/>
										<SortHeader
											label="Content"
											field="contentType"
											currentField={sortField}
											currentDirection={sortDirection}
											onSort={handleSort}
										/>
										<SortHeader
											label="Updated"
											field="updatedAt"
											currentField={sortField}
											currentDirection={sortDirection}
											onSort={handleSort}
										/>
									</div>

									{/* Table Body */}
									<div className="divide-y divide-border">
										{filteredFiles.map((file) => (
											<FileRow key={file.id} file={file} />
										))}
									</div>

									{/* Footer */}
									<div className="px-5 py-3 bg-card border-t border-border text-xs text-muted-foreground">
										Showing {filteredFiles.length} of {files.length} files
									</div>
								</div>
							</div>
						)}
					</>
				)}
			</div>
		</div>
	);
}

function FileRow({ file }: { file: LibraryFile }) {
	// Extract just the filename from the full path
	const pathParts = file.path.split("/");
	const filename = pathParts[pathParts.length - 1];
	const directory = pathParts.slice(0, -1).join("/");

	return (
		<div className="grid grid-cols-[1fr_100px_80px_100px_100px] gap-4 px-5 py-3 hover:bg-accent transition-colors group">
			{/* File Path */}
			<div className="min-w-0">
				<div className="flex items-center gap-2">
					<FileVideo size={14} className="text-muted-foreground shrink-0" />
					<span className="text-sm text-foreground font-medium truncate">
						{filename}
					</span>
				</div>
				<p
					className="text-xs text-muted-foreground truncate mt-0.5 ml-5"
					title={file.path}
				>
					{directory}
				</p>
			</div>

			{/* Size */}
			<div className="flex items-center">
				<span className="text-sm text-foreground">
					{formatFileSize(file.size_bytes)}
				</span>
			</div>

			{/* Status */}
			<div className="flex items-center">
				<StatusBadge status={file.status} />
			</div>

			{/* Content Type */}
			<div className="flex items-center">
				<ContentTypeBadge contentType={file.content_type} />
			</div>

			{/* Updated */}
			<div className="flex items-center">
				<span className="text-xs text-muted-foreground">
					{formatTimeAgo(file.updated_at)}
				</span>
			</div>
		</div>
	);
}

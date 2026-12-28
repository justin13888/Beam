import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute, Link } from "@tanstack/react-router";
import {
	ChevronRight,
	FileVideo,
	FolderOpen,
	Library as LibraryIcon,
	Plus,
	RefreshCw,
	Scan,
	Trash2,
} from "lucide-react";
import { useId, useState } from "react";
import { toast } from "sonner";
import { useLibraryScans, useStartScan } from "@/components/admin/libraryScans";
import { ScanBadge, ScanReport } from "@/components/admin/ScanStatus";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useAuth } from "@/hooks/auth";
import { useFailureToast } from "@/hooks/failureToast";
import { usePageTitle } from "@/hooks/usePageTitle";
import { apiClient } from "@/lib/apiClient";
import { isUnderWay } from "@/lib/libraryScan";
import { apiError } from "@/lib/problem";
import { requireSignIn } from "@/lib/routeGuards";
import { RouteError } from "../components/RouteError";

// `/libraries/` -- an index route, not a layout.
//
// While this file was `libraries.tsx` the router treated it as the *parent* of
// `/libraries/$id`, and it renders no `<Outlet />`, so navigating to a library
// detail page silently rendered the library list instead. Every test mocked the
// router away, so nothing could see it.
export const Route = createFileRoute("/libraries/")({
	beforeLoad: requireSignIn,
	errorComponent: RouteError,
	component: LibrariesPage,
});

export function LibrariesPage() {
	usePageTitle("Libraries");
	const { isAuthenticated, user } = useAuth();
	const isAdmin = user?.is_admin ?? false;
	const queryClient = useQueryClient();
	const {
		data,
		isLoading: loading,
		error,
		refetch,
	} = useQuery({
		queryKey: ["libraries"],
		queryFn: async () => {
			const { data, error } = await apiClient.GET("/v1/libraries", {
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to load libraries");
			return data.items;
		},
		enabled: isAuthenticated,
	});

	const invalidateLibraries = () =>
		queryClient.invalidateQueries({ queryKey: ["libraries"] });

	const createLibraryMutation = useMutation({
		mutationFn: async (vars: { name: string; rootPath: string }) => {
			const { data, error } = await apiClient.POST("/v1/admin/libraries", {
				body: { name: vars.name, root_path: vars.rootPath },
				credentials: "include",
			});
			if (error) throw apiError(error, "Failed to create library");
			return data;
		},
	});

	const scanLibraryMutation = useStartScan();

	const deleteLibraryMutation = useMutation({
		mutationFn: async (libraryId: string) => {
			const { error, response } = await apiClient.DELETE(
				"/v1/admin/libraries/{id}",
				{
					params: { path: { id: libraryId } },
					credentials: "include",
				},
			);
			if (error || !response.ok)
				throw apiError(error, "Failed to delete library");
		},
	});

	const [name, setName] = useState("");
	const [rootPath, setRootPath] = useState("");
	const [showCreateForm, setShowCreateForm] = useState(false);
	const libNameId = useId();
	const libRootPathId = useId();
	const [scanningIds, setScanningIds] = useState<Set<string>>(new Set());

	const handleCreate = async (e: React.FormEvent) => {
		e.preventDefault();
		try {
			await createLibraryMutation.mutateAsync({ name, rootPath });
			invalidateLibraries();
			setName("");
			setRootPath("");
			setShowCreateForm(false);
			toast.success(`Library "${name}" created`);
		} catch {
			// createLibraryMutation.error surfaces the error in the form
		}
	};

	const handleScan = async (libraryId: string, libraryName: string) => {
		setScanningIds((prev) => new Set(prev).add(libraryId));
		try {
			const outcome = await scanLibraryMutation.mutateAsync(libraryId);
			toast.info(
				outcome === "started"
					? `Scan started for "${libraryName}"`
					: `"${libraryName}" is already being scanned`,
			);
		} catch (err) {
			toast.error(
				`Failed to scan "${libraryName}": ${err instanceof Error ? err.message : "unknown error"}`,
			);
		} finally {
			setScanningIds((prev) => {
				const next = new Set(prev);
				next.delete(libraryId);
				return next;
			});
		}
	};

	const reportFailure = useFailureToast();
	const handleDelete = async (libraryId: string, libraryName: string) => {
		if (
			!confirm(
				`Are you sure you want to delete "${libraryName}"? This will remove all indexed files.`,
			)
		) {
			return;
		}
		try {
			await deleteLibraryMutation.mutateAsync(libraryId);
			invalidateLibraries();
			toast.success(`Library "${libraryName}" deleted`);
		} catch (err) {
			reportFailure(`Failed to delete "${libraryName}"`, err);
		}
	};

	const libraries = data ?? [];
	const scans = useLibraryScans(libraries.map((library) => library.id));
	const creating = createLibraryMutation.isPending;
	const createError = createLibraryMutation.error;

	return (
		<div className="min-h-screen">
			<div className="max-w-7xl mx-auto px-4 py-8 sm:px-6">
				{/* Header */}
				<div className="flex flex-wrap items-center justify-between gap-4 mb-8">
					<div>
						<h1 className="text-3xl font-bold text-foreground flex items-center gap-3">
							<LibraryIcon className="text-link" size={32} />
							Libraries
						</h1>
						<p className="text-muted-foreground mt-1">
							{isAdmin
								? "Manage your media libraries and file indexing"
								: "Browse your media libraries"}
						</p>
					</div>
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
								onClick={() => setShowCreateForm(!showCreateForm)}
								className="bg-primary hover:bg-primary-hover text-primary-foreground"
							>
								<Plus size={16} className="mr-2" />
								Add Library
							</Button>
						)}
					</div>
				</div>

				{/* Create Form */}
				{isAdmin && showCreateForm && (
					<div className="mb-8 p-6 rounded-xl bg-card border border-border shadow-lg">
						<h2 className="text-xl font-semibold text-foreground mb-4">
							Create New Library
						</h2>
						<form
							onSubmit={handleCreate}
							className="flex flex-col gap-4 sm:flex-row sm:items-end"
						>
							<div className="flex-1 space-y-2">
								<Label htmlFor={libNameId} className="text-foreground">
									Name
								</Label>
								<Input
									id={libNameId}
									value={name}
									onChange={(e) => setName(e.target.value)}
									placeholder="e.g. Movies"
									required
									className="bg-card border-border text-foreground placeholder:text-muted-foreground focus:border-ring"
								/>
							</div>
							<div className="flex-1 space-y-2">
								<Label htmlFor={libRootPathId} className="text-foreground">
									Root Path
								</Label>
								<Input
									id={libRootPathId}
									value={rootPath}
									onChange={(e) => setRootPath(e.target.value)}
									placeholder="/media/movies"
									required
									className="bg-card border-border text-foreground placeholder:text-muted-foreground focus:border-ring"
								/>
							</div>
							<div className="flex gap-2">
								<Button
									type="button"
									variant="outline"
									onClick={() => setShowCreateForm(false)}
									className="border-border text-foreground hover:bg-accent"
								>
									Cancel
								</Button>
								<Button
									type="submit"
									disabled={creating}
									className="bg-primary hover:bg-primary-hover text-primary-foreground"
								>
									{creating ? (
										<RefreshCw size={16} className="animate-spin mr-2" />
									) : (
										<Plus size={16} className="mr-2" />
									)}
									Create
								</Button>
							</div>
						</form>
						{createError && (
							<p className="text-danger text-sm mt-3">
								Error: {createError.message}
							</p>
						)}
					</div>
				)}

				{/* Libraries Grid */}
				{loading ? (
					<div className="flex items-center gap-3 text-muted-foreground py-12">
						<RefreshCw className="animate-spin" size={20} />
						<span className="text-lg">Loading libraries...</span>
					</div>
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
				) : libraries.length === 0 ? (
					<div className="text-center py-20 rounded-xl border border-dashed border-border bg-card">
						<FolderOpen
							className="mx-auto text-muted-foreground mb-4"
							size={56}
						/>
						<h3 className="text-xl font-semibold text-muted-foreground mb-2">
							No libraries yet
						</h3>
						<p className="text-muted-foreground mb-6">
							{isAdmin
								? "Create your first library to start indexing media files."
								: "Libraries you can watch appear here."}
						</p>
						{isAdmin && (
							<Button
								onClick={() => setShowCreateForm(true)}
								className="bg-primary hover:bg-primary-hover text-primary-foreground"
							>
								<Plus size={16} className="mr-2" />
								Create Library
							</Button>
						)}
					</div>
				) : (
					<div className="grid grid-cols-1 md:grid-cols-2 xl:grid-cols-3 gap-5">
						{libraries.map((lib) => {
							const scan = scans.get(lib.id);
							const isScanning = scanningIds.has(lib.id) || isUnderWay(scan);
							return (
								<div
									key={lib.id}
									className="group relative rounded-xl bg-card border border-border hover:border-link/40 transition-all duration-300 hover:shadow-lg overflow-hidden"
								>
									{/* Card Header */}
									<div className="p-5 pb-3">
										<div className="flex items-start justify-between mb-3">
											<div className="flex-1 min-w-0">
												<h3 className="font-semibold text-lg text-foreground truncate">
													{lib.name}
												</h3>
												{lib.description && (
													<p className="text-sm text-muted-foreground mt-0.5 truncate">
														{lib.description}
													</p>
												)}
											</div>
											{isAdmin && <ScanBadge library={lib} scan={scan} />}
										</div>

										{/* Stats */}
										<div className="flex items-center gap-4 text-sm text-muted-foreground mb-4">
											<span className="flex items-center gap-1.5">
												<FileVideo
													size={14}
													className="text-muted-foreground"
												/>
												{lib.file_count} files
											</span>
											{isAdmin && lib.last_scan_file_count != null && (
												<span className="flex items-center gap-1.5">
													<Scan size={14} className="text-muted-foreground" />
													{lib.last_scan_file_count} scanned
												</span>
											)}
										</div>
										{scan && <ScanReport scan={scan} />}
									</div>

									{/* Card Actions */}
									<div className="px-5 pb-4 flex items-center gap-2">
										<Link
											to="/libraries/$id"
											params={{ id: lib.id }}
											className="flex-1"
										>
											<Button
												variant="outline"
												className="w-full border-border text-foreground hover:bg-accent hover:text-foreground text-sm"
											>
												View Files
												<ChevronRight size={14} className="ml-1" />
											</Button>
										</Link>
										{isAdmin && (
											<>
												<Button
													variant="outline"
													className="border-border text-foreground hover:bg-accent hover:text-link hover:border-link/40"
													onClick={() => handleScan(lib.id, lib.name)}
													disabled={isScanning}
													title="Scan library"
													aria-label={`Scan ${lib.name}`}
												>
													{isScanning ? (
														<RefreshCw size={16} className="animate-spin" />
													) : (
														<Scan size={16} />
													)}
												</Button>
												<Button
													variant="outline"
													className="border-border text-foreground hover:bg-danger/10 hover:text-danger hover:border-danger/40"
													onClick={() => handleDelete(lib.id, lib.name)}
													title="Delete library"
													aria-label={`Delete ${lib.name}`}
												>
													<Trash2 size={16} />
												</Button>
											</>
										)}
									</div>
								</div>
							);
						})}
					</div>
				)}
			</div>
		</div>
	);
}

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ApiError } from "../../shared/api/client";
import { packsApi } from "../../shared/api/packs";
import { projectsApi } from "../../shared/api/projects";
import type { Project, ProjectCreative } from "../../shared/api/types";
import {
	EMPTY_PROJECT_CREATIVE,
	ProjectCreativeForm,
} from "./ProjectCreativeForm";

type Props = {
	selectedId: string | null;
	onSelect: (id: string) => void;
};

export function ProjectsSidebar({ selectedId, onSelect }: Props) {
	const queryClient = useQueryClient();
	const [name, setName] = useState("");
	const [rootPath, setRootPath] = useState("");
	const [creative, setCreative] = useState<ProjectCreative>({
		...EMPTY_PROJECT_CREATIVE,
	});
	const [importFile, setImportFile] = useState<File | null>(null);
	const [importName, setImportName] = useState("");

	const projects = useQuery({
		queryKey: ["projects"],
		queryFn: () => projectsApi.list(100),
	});

	const create = useMutation({
		mutationFn: () =>
			projectsApi.create({
				name,
				root_path: rootPath.trim() || undefined,
				creative,
			}),
		onSuccess: (result) => {
			setName("");
			setCreative({ ...EMPTY_PROJECT_CREATIVE });
			onSelect(result.data.id);
			void queryClient.invalidateQueries({ queryKey: ["projects"] });
		},
	});

	const importPack = useMutation({
		mutationFn: (file: File) =>
			packsApi.import(file, { name: importName.trim() || undefined }),
		onSuccess: (result) => {
			setImportFile(null);
			setImportName("");
			onSelect(result.data.project.id);
			void queryClient.invalidateQueries({ queryKey: ["projects"] });
			void queryClient.invalidateQueries({ queryKey: ["assets"] });
		},
	});

	const error = create.error instanceof ApiError ? create.error.message : null;
	const importError =
		importPack.error instanceof ApiError ? importPack.error.message : null;

	return (
		<aside className="sidebar">
			<form
				className="create-project"
				onSubmit={(event) => {
					event.preventDefault();
					create.mutate();
				}}
			>
				<label>
					新工程
					<input
						id="new-project-name"
						data-guide-id="new-project-name"
						value={name}
						onChange={(event) => setName(event.target.value)}
						placeholder="工程名"
						maxLength={200}
					/>
				</label>
				<label>
					工程目录
					<input
						data-guide-id="new-project-root"
						value={rootPath}
						onChange={(event) => setRootPath(event.target.value)}
						placeholder="留空则保存到应用数据目录 projects/"
					/>
				</label>
				<details
					className="create-project-creative"
					data-guide-id="new-project-creative"
				>
					<summary data-testid="new-project-creative-toggle">
						创作设定（画风 / 人物 / 场景，可选）
					</summary>
					<ProjectCreativeForm
						value={creative}
						onChange={setCreative}
						compact
					/>
				</details>
				<button
					type="submit"
					data-guide-id="new-project-submit"
					disabled={create.isPending || !name.trim()}
				>
					{create.isPending ? "创建中…" : "创建工程"}
				</button>
				{error ? <p className="form-error">{error}</p> : null}
			</form>

			<form
				className="create-project"
				onSubmit={(event) => {
					event.preventDefault();
					if (importFile) importPack.mutate(importFile);
				}}
			>
				<label className="file-pick">
					选择 .sdwpack
					<input
						aria-label="导入 .sdwpack"
						type="file"
						accept=".sdwpack,.zip,application/zip"
						onChange={(event) => {
							setImportFile(event.target.files?.[0] ?? null);
						}}
					/>
				</label>
				{importFile ? (
					<span className="muted file-picked">{importFile.name}</span>
				) : null}
				<label>
					导入工程名
					<input
						aria-label="导入工程名"
						value={importName}
						onChange={(event) => setImportName(event.target.value)}
						placeholder="留空用包里的工程名"
						maxLength={200}
					/>
				</label>
				<button type="submit" disabled={!importFile || importPack.isPending}>
					{importPack.isPending ? "导入中…" : "导入工程"}
				</button>
				{importError ? <p className="form-error">{importError}</p> : null}
			</form>

			<div className="section-title">
				工程
				<span>{projects.data?.data.length ?? 0}</span>
			</div>

			{projects.isLoading ? <p className="muted">加载中…</p> : null}
			{projects.isError ? <p className="form-error">工程列表加载失败</p> : null}

			<ul className="project-list">
				{projects.data?.data.map((project: Project) => (
					<li key={project.id}>
						<button
							type="button"
							className={
								project.id === selectedId ? "project active" : "project"
							}
							onClick={() => onSelect(project.id)}
						>
							<span className="project-name">{project.name}</span>
							<span className={`badge ${project.status}`}>
								{project.status}
							</span>
						</button>
					</li>
				))}
			</ul>

			{projects.data && projects.data.data.length === 0 ? (
				<p className="muted">还没有工程</p>
			) : null}
		</aside>
	);
}

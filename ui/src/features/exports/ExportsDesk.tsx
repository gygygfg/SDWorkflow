import { useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";
import { ComponentScope } from "../../app/ComponentScope";
import { projectsApi } from "../../shared/api/projects";
import { FilesModeTabs } from "../files/FilesModeTabs";
import { AdobeExportPanel } from "./AdobeExportPanel";
import { BatchExportPanel } from "./BatchExportPanel";

type Props = {
	projectId: string | null;
	onShowProject?: () => void;
};

/** 文件 → 导出：左工程勾选，右批次导出与结果。 */
export function ExportsDesk({ projectId, onShowProject }: Props) {
	const [selected, setSelected] = useState<string[]>([]);
	const [initialized, setInitialized] = useState(false);
	const [query, setQuery] = useState("");

	const projects = useQuery({
		queryKey: ["projects"],
		queryFn: () => projectsApi.list(100),
	});

	useEffect(() => {
		if (initialized || !projectId) return;
		setSelected([projectId]);
		setInitialized(true);
	}, [initialized, projectId]);

	const rows = projects.data?.data ?? [];
	const visible = useMemo(() => {
		const needle = query.trim().toLowerCase();
		if (!needle) return rows;
		return rows.filter((project) =>
			project.name.toLowerCase().includes(needle),
		);
	}, [query, rows]);

	const toggle = (id: string) =>
		setSelected((current) =>
			current.includes(id)
				? current.filter((item) => item !== id)
				: [...current, id],
		);

	return (
		<>
			<aside className="sidebar exports-sidebar">
				<div className="section-title">
					工程
					<span>
						{selected.length} 已选 / {rows.length}
					</span>
				</div>
				<input
					className="side-search"
					aria-label="筛选导出工程"
					placeholder="筛选工程"
					value={query}
					onChange={(event) => setQuery(event.target.value)}
				/>
				<div className="side-actions">
					<button
						type="button"
						className="ghost small"
						onClick={() =>
							setSelected((current) => [
								...new Set([
									...current,
									...visible.map((project) => project.id),
								]),
							])
						}
						disabled={visible.length === 0}
					>
						全选
					</button>
					<button
						type="button"
						className="ghost small"
						onClick={() => setSelected([])}
						disabled={selected.length === 0}
					>
						清空
					</button>
				</div>
				<ul className="export-project-list">
					{visible.map((project) => (
						<li key={project.id}>
							<label className="export-project">
								<input
									type="checkbox"
									checked={selected.includes(project.id)}
									onChange={() => toggle(project.id)}
								/>
								<span>{project.name}</span>
								<em>{project.status}</em>
							</label>
						</li>
					))}
				</ul>
				{visible.length === 0 ? (
					<p className="muted">没有匹配的工程。</p>
				) : null}
				{projects.data && projects.data.data.length === 0 ? (
					<p className="muted">还没有工程。</p>
				) : null}
			</aside>

			<ComponentScope
				as="main"
				componentId="exports-desk"
				label="批次导出"
				configCategory="creative"
				allowHide={false}
				className="content exports-desk"
			>
				<FilesModeTabs
					mode="exports"
					onChange={(next) => {
						if (next === "project") onShowProject?.();
					}}
				/>
				<AdobeExportPanel projectId={projectId} />
				<BatchExportPanel
					projectId={projectId}
					selected={selected}
					onSelectedChange={setSelected}
				/>
			</ComponentScope>
		</>
	);
}

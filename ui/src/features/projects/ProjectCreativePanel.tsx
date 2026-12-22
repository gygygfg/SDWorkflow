import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";

import { projectsApi } from "../../shared/api/projects";
import type { ProjectCreative } from "../../shared/api/types";
import {
	EMPTY_PROJECT_CREATIVE,
	ProjectCreativeForm,
} from "./ProjectCreativeForm";
import { ProjectCreativePreview } from "./ProjectCreativePreview";

type Props = {
	projectId: string;
	/** 工程主页和配置页共用同一套弹窗编辑。 */
	collapsible?: boolean;
};

function creativeSummary(value: ProjectCreative): string {
	const parts = [
		value.genre ? `题材 ${value.genre}` : "",
		value.visual_style ? `画风 ${value.visual_style}` : "",
		value.visual_style_id ? "已选风格卡" : "",
		(value.character_ids?.length ?? 0) > 0
			? `${value.character_ids?.length ?? 0} 位人物`
			: "",
		(value.scenes?.length ?? 0) > 0
			? `${value.scenes?.length ?? 0} 个场景`
			: "",
		value.aspect_ratio ? value.aspect_ratio : "",
	];
	const present = parts.filter(Boolean);
	return present.length > 0 ? present.join(" · ") : "尚未填写创作设定";
}

/** 工程创作脚手架：卡片摘要 + 统一弹窗编辑。 */
export function ProjectCreativePanel({ projectId }: Props) {
	const queryClient = useQueryClient();
	const [value, setValue] = useState<ProjectCreative>({
		...EMPTY_PROJECT_CREATIVE,
	});
	const [message, setMessage] = useState<string | null>(null);
	const [editorOpen, setEditorOpen] = useState(false);
	const dirty = useRef(false);

	const project = useQuery({
		queryKey: ["project", projectId],
		queryFn: () => projectsApi.get(projectId),
	});

	useEffect(() => {
		void projectId;
		dirty.current = false;
		setValue({ ...EMPTY_PROJECT_CREATIVE });
		setMessage(null);
		setEditorOpen(false);
	}, [projectId]);

	useEffect(() => {
		if (!project.data || dirty.current) return;
		setValue({
			...EMPTY_PROJECT_CREATIVE,
			...(project.data.data.creative ?? {}),
		});
	}, [project.data]);

	const save = useMutation({
		mutationFn: () => projectsApi.update(projectId, { creative: value }),
		onSuccess: (result) => {
			dirty.current = false;
			setValue({
				...EMPTY_PROJECT_CREATIVE,
				...(result.data.creative ?? {}),
			});
			queryClient.setQueryData(["project", projectId], result);
			setMessage("项目设定已保存，后续生成会自动引用");
			setEditorOpen(false);
			void queryClient.invalidateQueries({ queryKey: ["project", projectId] });
			void queryClient.invalidateQueries({ queryKey: ["projects"] });
		},
		onError: (error) => {
			setMessage(error instanceof Error ? error.message : "保存失败");
		},
	});

	const update = (next: ProjectCreative) => {
		dirty.current = true;
		setMessage(null);
		setValue(next);
	};

	const projectData = project.data;
	const previewCreative =
		projectData?.data.creative ?? {
			...EMPTY_PROJECT_CREATIVE,
			aspect_ratio: "",
			language: "",
		};
	const closeEditor = useCallback(() => {
		dirty.current = false;
		setValue({
			...EMPTY_PROJECT_CREATIVE,
			...(projectData?.data.creative ?? {}),
		});
		setMessage(null);
		setEditorOpen(false);
	}, [projectData]);

	useEffect(() => {
		if (!editorOpen) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") closeEditor();
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [closeEditor, editorOpen]);

	return (
		<>
			<section className="panel creative-panel" data-guide-id="project-creative">
				<div className="section-title">
					项目创作设定
					<span>{creativeSummary(value)}</span>
				</div>
				<div className="creative-summary-card">
					<div>
						<strong>画风、人物、场景与生成约束</strong>
						<p className="muted">
							图片/视频作业会自动带入这些信息，并经 AI 多轮补充细节。
						</p>
					</div>
					<button
						type="button"
						className="primary"
						data-testid="edit-project-creative"
						onClick={() => {
							dirty.current = false;
							setValue({
								...EMPTY_PROJECT_CREATIVE,
								...(project.data?.data.creative ?? {}),
							});
							setMessage(null);
							setEditorOpen(true);
						}}
						disabled={project.isLoading || project.isError}
					>
						编辑项目设定
					</button>
				</div>
				{message && !editorOpen ? (
					<p className="muted styles-message">{message}</p>
				) : null}
			</section>

			<ProjectCreativePreview
				projectId={projectId}
				creative={previewCreative}
			/>

			{editorOpen ? (
				<div
					className="modal-backdrop"
					role="none"
					onClick={closeEditor}
					onKeyDown={(event) => {
						if (event.key === "Escape") closeEditor();
					}}
				>
					<section
						className="generate-modal creative-edit-modal"
						role="dialog"
						aria-modal="true"
						aria-label="编辑项目设定"
						onClick={(event) => event.stopPropagation()}
						onKeyDown={(event) => event.stopPropagation()}
					>
						<header className="modal-head">
							<div>
								<b>项目创作设定</b>
								<span className="badge">画风 · 人物 · 镜头 · 声音</span>
							</div>
							<button
								type="button"
								className="ghost small"
								aria-label="关闭项目设定编辑"
								onClick={closeEditor}
							>
								×
							</button>
						</header>
						<div className="modal-body creative-edit-body">
							<ProjectCreativeForm
								value={value}
								onChange={update}
								projectId={projectId}
							/>
							<div className="modal-actions creative-actions">
								<button
									type="button"
									className="primary"
									data-testid="save-project-creative"
									onClick={() => save.mutate()}
									disabled={save.isPending || project.isLoading}
								>
									{save.isPending ? "保存中…" : "保存项目设定"}
								</button>
								<button type="button" className="ghost" onClick={closeEditor}>
									取消
								</button>
								<span className="muted">图片/视频作业会自动带入这些信息</span>
							</div>
							{message ? <p className="muted">{message}</p> : null}
							{save.error instanceof Error ? (
								<p className="form-error">{save.error.message}</p>
							) : null}
						</div>
					</section>
				</div>
			) : null}
		</>
	);
}

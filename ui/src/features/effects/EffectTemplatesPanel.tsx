import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useState } from "react";

import { effectsApi } from "../../shared/api/effects";
import type {
	EffectTemplate,
	EffectTemplateInput,
	ResourceScope,
} from "../../shared/api/types";

const EMPTY: EffectTemplateInput = {
	id: "",
	name: "",
	category: "transition",
	summary: "",
	prompt: "",
	negative: "",
	tags: [],
	params: {},
};

function toInput(effect: EffectTemplate): EffectTemplateInput {
	return {
		id: effect.id,
		name: effect.name,
		category: effect.category,
		summary: effect.summary,
		prompt: effect.prompt,
		negative: effect.negative,
		tags: effect.tags,
		params: effect.params,
	};
}

export function EffectTemplatesPanel({
	projectId,
}: {
	projectId: string | null;
}) {
	const queryClient = useQueryClient();
	const [scope, setScope] = useState<ResourceScope>(
		projectId ? "project" : "global",
	);
	const [editing, setEditing] = useState<EffectTemplate | null>(null);
	const [form, setForm] = useState<EffectTemplateInput>({ ...EMPTY });
	const [paramsText, setParamsText] = useState("{}");
	const [message, setMessage] = useState<string | null>(null);
	const [editorOpen, setEditorOpen] = useState(false);

	useEffect(() => {
		if (!projectId) setScope("global");
	}, [projectId]);

	useEffect(() => {
		void projectId;
		setEditing(null);
		setForm({ ...EMPTY });
		setParamsText("{}");
		setMessage(null);
		setEditorOpen(false);
	}, [projectId]);

	const closeEditor = useCallback(() => {
		setEditorOpen(false);
		setEditing(null);
		setForm({ ...EMPTY });
		setParamsText("{}");
	}, []);

	useEffect(() => {
		if (!editorOpen) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") closeEditor();
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [closeEditor, editorOpen]);

	const list = useQuery({
		queryKey: ["effects", "library", scope, projectId],
		enabled: scope === "global" || !!projectId,
		queryFn: () =>
			effectsApi.list({
				scope,
				project_id: scope === "project" ? (projectId as string) : undefined,
			}),
	});

	const rows = list.data?.data ?? [];

	const invalidate = () => {
		void queryClient.invalidateQueries({ queryKey: ["effects"] });
	};

	const save = useMutation({
		mutationFn: (targetScope: ResourceScope) => {
			let params: unknown;
			try {
				params = JSON.parse(paramsText || "{}");
			} catch (error) {
				throw new Error(
					`params 不是合法 JSON：${error instanceof Error ? error.message : String(error)}`,
				);
			}
			if (!params || typeof params !== "object" || Array.isArray(params)) {
				throw new Error("params 必须是 JSON 对象");
			}
			const card = { ...form, params };
			if (targetScope === "project" && !projectId) {
				throw new Error("先选择一个工程");
			}
			if (
				editing &&
				!editing.builtin &&
				!editing.readonly &&
				editing.scope === targetScope
			) {
				return effectsApi.update(editing.id, { ...card, id: editing.id });
			}
			return effectsApi.create({
				scope: targetScope,
				project_id: targetScope === "project" ? projectId : null,
				card: { ...card, id: undefined },
			});
		},
		onSuccess: (_result, targetScope) => {
			setMessage(
				targetScope === "global"
					? "已保存到全局特效模板"
					: "已保存到工程特效模板",
			);
			if (targetScope === "project" && scope === "global") {
				setScope("project");
			}
			closeEditor();
			invalidate();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "保存失败"),
	});

	const remove = useMutation({
		mutationFn: (id: string) => effectsApi.remove(id),
		onSuccess: () => {
			setMessage("已删除特效模板");
			closeEditor();
			invalidate();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "删除失败"),
	});

	const pick = (effect: EffectTemplate) => {
		setEditing(effect);
		setForm(toInput(effect));
		setParamsText(JSON.stringify(effect.params ?? {}, null, 2));
		setMessage(null);
		setEditorOpen(true);
	};

	const newCard = () => {
		setEditing(null);
		setForm({ ...EMPTY });
		setParamsText("{}");
		setMessage(null);
		setEditorOpen(true);
	};

	return (
		<main className="main effects-panel">
			<header className="project-header">
				<div>
					<h1>特效模板</h1>
					<p className="muted">
						统一管理转场、强调和文字特效提示词与参数；全局项会自动出现在工程中，内置项可编辑另存。
					</p>
				</div>
				<span className="badge">{rows.length} 个</span>
			</header>

			<section className="panel">
				<div className="config-actions">
					<button
						type="button"
						className={scope === "global" ? "nav-button active" : "nav-button"}
						onClick={() => setScope("global")}
					>
						全局
					</button>
					<button
						type="button"
						className={scope === "project" ? "nav-button active" : "nav-button"}
						onClick={() => setScope("project")}
						disabled={!projectId}
					>
						工程
					</button>
					<button type="button" className="ghost" onClick={newCard}>
						新建特效模板
					</button>
					<span className="muted">
						{scope === "global"
							? "内置 + 自定义全局"
							: projectId
								? "全局继承 + 当前工程"
								: "先选择一个工程"}
					</span>
				</div>
				<ul className="effect-card-grid">
					{rows.map((effect) => (
						<li key={effect.id} className="effect-card">
							<button
								type="button"
								className="effect-card-main"
								aria-label={effect.name}
								title={effect.summary || effect.name}
								onClick={() => pick(effect)}
							>
								<strong>{effect.name}</strong>
								{effect.summary ? (
									<span className="muted">{effect.summary}</span>
								) : null}
								<span className="character-card-badges">
									<span className="badge">{effect.category || "effect"}</span>
									{effect.builtin ? <span className="badge">内置</span> : null}
									{!effect.builtin ? (
										<span
											className={
												effect.scope === "global" ? "badge" : "badge active"
											}
										>
											{effect.scope === "global" ? "全局" : "工程"}
										</span>
									) : null}
								</span>
							</button>
							<div className="character-actions">
								<button
									type="button"
									className="ghost small"
									onClick={() => pick(effect)}
								>
									编辑
								</button>
								{!effect.builtin && !effect.readonly ? (
									<button
										type="button"
										className="ghost small danger-text"
										onClick={() => remove.mutate(effect.id)}
										disabled={remove.isPending}
									>
										删除
									</button>
								) : null}
							</div>
						</li>
					))}
				</ul>
				{rows.length === 0 ? (
					<p className="muted">
						{scope === "project" && !projectId
							? "先选择一个工程。"
							: "还没有特效模板。"}
					</p>
				) : null}
			</section>

			{message && !editorOpen ? (
				<p className="muted styles-message">{message}</p>
			) : null}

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
						className="generate-modal effect-edit-modal"
						role="dialog"
						aria-modal="true"
						aria-label="编辑特效模板"
						onClick={(event) => event.stopPropagation()}
						onKeyDown={(event) => event.stopPropagation()}
					>
						<header className="modal-head">
							<div>
								<b>{editing ? editing.name : "新建特效模板"}</b>
								{editing?.builtin ? (
									<span className="badge">内置 · 保存为副本</span>
								) : null}
							</div>
							<button
								type="button"
								className="ghost small"
								aria-label="关闭特效模板编辑"
								onClick={closeEditor}
							>
								×
							</button>
						</header>
						<div className="modal-body effect-edit-body">
							{editing?.builtin ? (
								<p className="muted">
									内置特效模板不可原地修改；填写后选择保存到全局或项目会创建自定义副本。
								</p>
							) : null}
							<div className="prompt-grid">
								<label className="prompt-field">
									{editing ? "ID（保存副本时自动生成）" : "ID（留空自动生成）"}
									<input
										value={editing ? editing.id : (form.id ?? "")}
										disabled={Boolean(editing)}
										onChange={(event) =>
											setForm({ ...form, id: event.target.value })
										}
									/>
								</label>
								<label className="prompt-field">
									名称
									<input
										value={form.name}
										onChange={(event) =>
											setForm({ ...form, name: event.target.value })
										}
									/>
								</label>
								<label className="prompt-field">
									分类
									<input
										value={form.category ?? ""}
										onChange={(event) =>
											setForm({ ...form, category: event.target.value })
										}
									/>
								</label>
								<label className="prompt-field">
									标签（逗号分隔）
									<input
										value={(form.tags ?? []).join(", ")}
										onChange={(event) =>
											setForm({
												...form,
												tags: event.target.value
													.split(",")
													.map((item) => item.trim())
													.filter(Boolean),
											})
										}
									/>
								</label>
							</div>
							<label className="prompt-field">
								摘要
								<input
									value={form.summary ?? ""}
									onChange={(event) =>
										setForm({ ...form, summary: event.target.value })
									}
								/>
							</label>
							<label className="prompt-field">
								提示词
								<textarea
									rows={3}
									value={form.prompt ?? ""}
									onChange={(event) =>
										setForm({ ...form, prompt: event.target.value })
									}
								/>
							</label>
							<label className="prompt-field">
								负面提示
								<input
									value={form.negative ?? ""}
									onChange={(event) =>
										setForm({ ...form, negative: event.target.value })
									}
								/>
							</label>
							<label className="prompt-field">
								参数 JSON
								<textarea
									rows={5}
									value={paramsText}
									onChange={(event) => setParamsText(event.target.value)}
									spellCheck={false}
								/>
							</label>

							<div className="modal-actions effect-edit-actions">
								<button
									type="button"
									onClick={() => save.mutate("global")}
									disabled={!form.name.trim() || save.isPending}
								>
									{save.isPending ? "保存中…" : "保存到全局"}
								</button>
								<button
									type="button"
									className="ghost"
									onClick={() => save.mutate("project")}
									disabled={!projectId || !form.name.trim() || save.isPending}
									title={!projectId ? "先选择一个工程" : undefined}
								>
									{save.isPending ? "保存中…" : "保存到项目"}
								</button>
								{editing && !editing.builtin && !editing.readonly ? (
									<button
										type="button"
										className="ghost danger-text"
										onClick={() => remove.mutate(editing.id)}
										disabled={remove.isPending}
									>
										删除
									</button>
								) : null}
								<button type="button" className="ghost" onClick={closeEditor}>
									取消
								</button>
							</div>
							{save.error instanceof Error ? (
								<p className="form-error">{save.error.message}</p>
							) : null}
							{remove.error instanceof Error ? (
								<p className="form-error">{remove.error.message}</p>
							) : null}
							{message ? <p className="muted">{message}</p> : null}
						</div>
					</section>
				</div>
			) : null}
		</main>
	);
}

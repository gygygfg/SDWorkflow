import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useState } from "react";
import { effectsApi, effectsQueryKey } from "../../shared/api/effects";
import type {
	EffectTemplate,
	EffectTemplateInput,
	ResourceScope,
} from "../../shared/api/types";
import { useModalEscape } from "../../shared/useModalEscape";
import { useResourceScope } from "../../shared/useResourceScope";
import {
	completeResourceSave,
	handleResourceMutationError,
	invalidateResourceQueries,
	LabeledInput,
	ResourceEditorFooter,
	ResourceMessage,
	ResourceModalHeader,
	ScopeBadges,
	ScopeToolbar,
	useResourceDeleteMutation,
} from "../resources/resourceShared";

const EMPTY: EffectTemplateInput = {
	id: "",
	name: "",
	category: "transition",
	summary: "",
	renderer: "fade",
	tags: [],
	params: {},
};

function toInput(effect: EffectTemplate): EffectTemplateInput {
	return {
		id: effect.id,
		name: effect.name,
		category: effect.category,
		summary: effect.summary,
		renderer: effect.renderer,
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
	const [scope, setScope] = useResourceScope(projectId);
	const [editing, setEditing] = useState<EffectTemplate | null>(null);
	const [form, setForm] = useState<EffectTemplateInput>({ ...EMPTY });
	const [paramsText, setParamsText] = useState("{}");
	const [message, setMessage] = useState<string | null>(null);
	const [editorOpen, setEditorOpen] = useState(false);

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

	useModalEscape(editorOpen, closeEditor);

	const list = useQuery({
		queryKey: effectsQueryKey(
			scope === "project" ? projectId : null,
			scope,
		),
		enabled: scope === "global" || !!projectId,
		queryFn: () =>
			effectsApi.list({
				scope,
				project_id: scope === "project" ? (projectId as string) : undefined,
			}),
	});

	const rows = list.data?.data ?? [];

	const invalidate = () =>
		invalidateResourceQueries(queryClient, [["effects"]]);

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
			completeResourceSave({
				targetScope,
				scope,
				setScope,
				closeEditor,
				invalidate,
				setMessage,
				message:
					targetScope === "global"
						? "已保存到全局特效模板"
						: "已保存到工程特效模板",
			});
		},
		onError: (error) => handleResourceMutationError(error, setMessage),
	});

	const remove = useResourceDeleteMutation({
		mutationFn: (id: string) => effectsApi.remove(id),
		successMessage: "已删除特效模板",
		setMessage,
		closeEditor,
		invalidate,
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
						统一管理程序化转场、强调和文字特效渲染器；全局项会自动出现在工程中，内置项可编辑另存。
					</p>
				</div>
				<span className="badge">{rows.length} 个</span>
			</header>

			<section className="panel">
				<ScopeToolbar
					scope={scope}
					setScope={setScope}
					projectId={projectId}
					newLabel="新建特效模板"
					newTestId="effect-new"
					onNew={newCard}
				/>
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
									<ScopeBadges builtin={effect.builtin} scope={effect.scope} />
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

			<ResourceMessage
				message={message}
				editorOpen={editorOpen}
				testId="effect-message"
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
						className="generate-modal effect-edit-modal"
						role="dialog"
						aria-modal="true"
						aria-label="编辑特效模板"
						onClick={(event) => event.stopPropagation()}
						onKeyDown={(event) => event.stopPropagation()}
					>
						<ResourceModalHeader
							name={editing?.name}
							newLabel="新建特效模板"
							builtin={editing?.builtin}
							testIdPrefix="effect"
							closeLabel="关闭特效模板编辑"
							onClose={closeEditor}
						/>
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
								<LabeledInput
									label="名称"
									value={form.name}
									onChange={(name) => setForm({ ...form, name })}
								/>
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
							<LabeledInput
								label="摘要"
								value={form.summary}
								onChange={(summary) => setForm({ ...form, summary })}
							/>
							<label className="prompt-field">
								程序渲染器
								<select
									value={form.renderer}
									onChange={(event) =>
										setForm({ ...form, renderer: event.target.value })
									}
								>
									<option value="fade">淡入淡出</option>
									<option value="whip_pan">甩镜</option>
									<option value="freeze_zoom">定格推近</option>
									<option value="title_pop">标题弹入</option>
								</select>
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

							<ResourceEditorFooter
								actionsClassName="effect-edit-actions"
								editing={editing}
								formName={form.name}
								projectId={projectId}
								save={save}
								remove={remove}
								closeEditor={closeEditor}
								message={message}
								testIdPrefix="effect"
							/>
						</div>
					</section>
				</div>
			) : null}
		</main>
	);
}

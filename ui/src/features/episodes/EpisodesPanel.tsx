import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useState } from "react";

import { episodesApi } from "../../shared/api/episodes";
import type { Episode, EpisodeStatus } from "../../shared/api/types";

type EpisodeForm = {
	number: string;
	title: string;
	summary: string;
	status: EpisodeStatus;
};

const EMPTY: EpisodeForm = {
	number: "",
	title: "",
	summary: "",
	status: "planned",
};

const STATUS_LABEL: Record<EpisodeStatus, string> = {
	planned: "规划中",
	active: "制作中",
	done: "已完成",
};

function fromEpisode(episode: Episode): EpisodeForm {
	return {
		number: String(episode.number),
		title: episode.title,
		summary: episode.summary,
		status: episode.status,
	};
}

export function EpisodesPanel({ projectId }: { projectId: string }) {
	const queryClient = useQueryClient();
	const [editorOpen, setEditorOpen] = useState(false);
	const [editing, setEditing] = useState<Episode | null>(null);
	const [form, setForm] = useState<EpisodeForm>({ ...EMPTY });
	const [message, setMessage] = useState<string | null>(null);

	const episodes = useQuery({
		queryKey: ["episodes", projectId],
		queryFn: () => episodesApi.list(projectId),
	});

	useEffect(() => {
		void projectId;
		setEditorOpen(false);
		setEditing(null);
		setForm({ ...EMPTY });
		setMessage(null);
	}, [projectId]);

	const closeEditor = useCallback(() => {
		setEditorOpen(false);
		setEditing(null);
		setForm({ ...EMPTY });
	}, []);

	useEffect(() => {
		if (!editorOpen) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") closeEditor();
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [closeEditor, editorOpen]);

	const invalidate = () => {
		void queryClient.invalidateQueries({ queryKey: ["episodes", projectId] });
		void queryClient.invalidateQueries({ queryKey: ["project", projectId] });
	};

	const save = useMutation({
		mutationFn: () => {
			const rawNumber = form.number.trim();
			const number = rawNumber ? Number(rawNumber) : undefined;
			if (
				rawNumber &&
				(!Number.isInteger(number) || (number ?? 0) < 1 || (number ?? 0) > 9999)
			) {
				throw new Error("集数序号必须是 1-9999 的整数");
			}
			if (editing) {
				return episodesApi.update(editing.id, {
					...form,
					number,
				});
			}
			return episodesApi.create(projectId, {
				number,
				title: form.title,
				summary: form.summary,
				status: form.status,
			});
		},
		onSuccess: () => {
			setMessage(editing ? "已更新集数" : "已添加集数");
			closeEditor();
			invalidate();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "保存集数失败"),
	});

	const remove = useMutation({
		mutationFn: (id: string) => episodesApi.remove(id),
		onSuccess: () => {
			setMessage("已删除集数");
			invalidate();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "删除集数失败"),
	});

	const rows = episodes.data?.data ?? [];

	return (
		<section className="panel episodes-panel" data-testid="episodes-panel">
			<div className="section-title">
				集数
				<span>{rows.length} 集</span>
			</div>
			<div className="config-actions">
				<button
					type="button"
					className="primary"
					onClick={() => {
						setEditing(null);
						setForm({ ...EMPTY });
						setMessage(null);
						setEditorOpen(true);
					}}
				>
					＋ 添加集数
				</button>
				<span className="muted">
					用于组织本工程的创作进度，全局资源不跨工程共享。
				</span>
			</div>
			{episodes.isLoading ? <p className="muted">加载集数…</p> : null}
			{episodes.isError ? <p className="form-error">集数加载失败</p> : null}
			<div className="episode-card-grid">
				{rows.map((episode) => (
					<article key={episode.id} className="episode-card">
						<button
							type="button"
							className="episode-card-main"
							onClick={() => {
								setEditing(episode);
								setForm(fromEpisode(episode));
								setMessage(null);
								setEditorOpen(true);
							}}
						>
							<span className="episode-number">第 {episode.number} 集</span>
							<strong>{episode.title}</strong>
							<span className="muted episode-summary">
								{episode.summary || "暂无摘要"}
							</span>
							<span className={`badge episode-status ${episode.status}`}>
								{STATUS_LABEL[episode.status]}
							</span>
						</button>
						<div className="character-actions">
							<button
								type="button"
								className="ghost small"
								onClick={() => {
									setEditing(episode);
									setForm(fromEpisode(episode));
									setMessage(null);
									setEditorOpen(true);
								}}
							>
								编辑
							</button>
							<button
								type="button"
								className="ghost small danger-text"
								onClick={() => {
									if (
										window.confirm(
											`删除第 ${episode.number} 集「${episode.title}」？`,
										)
									) {
										remove.mutate(episode.id);
									}
								}}
								disabled={remove.isPending}
							>
								删除
							</button>
						</div>
					</article>
				))}
			</div>
			{episodes.data && rows.length === 0 ? (
				<p className="muted">还没有集数，点击“添加集数”开始。</p>
			) : null}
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
						className="generate-modal episode-edit-modal"
						role="dialog"
						aria-modal="true"
						aria-label="编辑集数"
						onClick={(event) => event.stopPropagation()}
						onKeyDown={(event) => event.stopPropagation()}
					>
						<header className="modal-head">
							<div>
								<b>{editing ? `第 ${editing.number} 集` : "添加集数"}</b>
							</div>
							<button
								type="button"
								className="ghost small"
								aria-label="关闭集数编辑"
								onClick={closeEditor}
							>
								×
							</button>
						</header>
						<div className="modal-body">
							<div className="prompt-grid">
								<label className="prompt-field">
									集数序号
									<input
										aria-label="集数序号"
										type="number"
										min={1}
										max={9999}
										value={form.number}
										onChange={(event) =>
											setForm({ ...form, number: event.target.value })
										}
										placeholder="留空自动递增"
									/>
								</label>
								<label className="prompt-field">
									状态
									<select
										aria-label="集数状态"
										value={form.status}
										onChange={(event) =>
											setForm({
												...form,
												status: event.target.value as EpisodeStatus,
											})
										}
									>
										<option value="planned">规划中</option>
										<option value="active">制作中</option>
										<option value="done">已完成</option>
									</select>
								</label>
							</div>
							<label className="prompt-field">
								标题
								<input
									aria-label="集数标题"
									value={form.title}
									onChange={(event) =>
										setForm({ ...form, title: event.target.value })
									}
									placeholder="例如：雨夜来客"
								/>
							</label>
							<label className="prompt-field">
								摘要
								<textarea
									aria-label="集数摘要"
									rows={4}
									value={form.summary}
									onChange={(event) =>
										setForm({ ...form, summary: event.target.value })
									}
									placeholder="本集剧情、镜头或制作备注"
								/>
							</label>
							<div className="modal-actions">
								<button
									type="button"
									className="primary"
									onClick={() => save.mutate()}
									disabled={!form.title.trim() || save.isPending}
								>
									{save.isPending ? "保存中…" : "保存集数"}
								</button>
								<button type="button" className="ghost" onClick={closeEditor}>
									取消
								</button>
							</div>
							{message ? <p className="form-error">{message}</p> : null}
						</div>
					</section>
				</div>
			) : null}
		</section>
	);
}

import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { jobsApi } from "../../shared/api/jobs";
import type { Job, JobState } from "../../shared/api/types";
import {
	groupJobsByProject,
	JobSummaryFields,
	useAllJobsQuery,
	useProjectNames,
} from "./jobsShared";

const STATES: Array<{ value: "all" | JobState; label: string }> = [
	{ value: "all", label: "全部状态" },
	{ value: "queued", label: "排队中" },
	{ value: "running", label: "运行中" },
	{ value: "succeeded", label: "已完成" },
	{ value: "failed", label: "失败" },
	{ value: "cancelled", label: "已取消" },
];

function QueueJobRow({
	job,
	selected,
	onToggle,
}: {
	job: Job;
	selected: string[];
	onToggle: (id: string) => void;
}) {
	const canCancel = job.state === "queued" || job.state === "running";
	return (
		<li>
			{canCancel ? (
				<input
					type="checkbox"
					aria-label={`选择作业 ${job.id}`}
					checked={selected.includes(job.id)}
					onChange={() => onToggle(job.id)}
				/>
			) : (
				<span className="muted">·</span>
			)}
			<JobSummaryFields
				job={job}
				time={new Date(job.created_at).toLocaleString()}
			/>
			{job.error ? <span className="form-error">{job.error}</span> : null}
		</li>
	);
}

function QueueProjectGroup({
	name,
	list,
	selected,
	onToggle,
}: {
	name: string;
	list: Job[];
	selected: string[];
	onToggle: (id: string) => void;
}) {
	const count = (state: JobState) =>
		list.filter((job) => job.state === state).length;
	return (
		<div className="timeline-track">
			<div className="section-subtitle">
				{name}
				<span>{list.length}</span>
			</div>
			<p className="muted job-group-counts">
				排队 {count("queued")} · 运行 {count("running")} · 完成{" "}
				{count("succeeded")} · 失败 {count("failed")} · 取消{" "}
				{count("cancelled")}
			</p>
			<ul className="job-list">
				{list.map((job) => (
					<QueueJobRow
						key={job.id}
						job={job}
						selected={selected}
						onToggle={onToggle}
					/>
				))}
			</ul>
		</div>
	);
}

export function JobsQueuePanel() {
	const queryClient = useQueryClient();
	const [stateFilter, setStateFilter] = useState<"all" | JobState>("all");
	const [selected, setSelected] = useState<string[]>([]);

	const jobs = useAllJobsQuery(["jobs", "all"]);
	const { names } = useProjectNames();

	const rows = jobs.data?.data ?? [];
	const visible = rows.filter(
		(job) => stateFilter === "all" || job.state === stateFilter,
	);
	const cancellable = visible.filter(
		(job) => job.state === "queued" || job.state === "running",
	);

	const cancel = useMutation({
		mutationFn: () => jobsApi.cancelMany(selected),
		onSuccess: () => {
			setSelected([]);
			void queryClient.invalidateQueries({ queryKey: ["jobs"] });
		},
	});

	const toggle = (id: string) => {
		setSelected((current) =>
			current.includes(id)
				? current.filter((item) => item !== id)
				: [...current, id],
		);
	};

	const groups = groupJobsByProject(visible);

	const report = cancel.data?.data;

	return (
		<main className="main">
			<section className="panel">
				<header className="panel-head">
					<div>
						<h2>任务队列</h2>
						<p className="muted">
							跨工程查看作业，按工程分组；可多选取消排队中/运行中的作业。
						</p>
					</div>
					<span className="muted">{rows.length} 条</span>
				</header>

				<div className="config-actions">
					<select
						aria-label="任务状态"
						value={stateFilter}
						onChange={(event) => {
							setStateFilter(event.target.value as "all" | JobState);
							setSelected([]);
						}}
					>
						{STATES.map((state) => (
							<option key={state.value} value={state.value}>
								{state.label}
							</option>
						))}
					</select>
					<button
						type="button"
						className="ghost"
						onClick={() => setSelected(cancellable.map((job) => job.id))}
						disabled={cancellable.length === 0}
					>
						全选可取消
					</button>
					<button
						type="button"
						className="ghost"
						onClick={() => setSelected([])}
						disabled={selected.length === 0}
					>
						清空
					</button>
					<button
						type="button"
						className="danger-text"
						onClick={() => cancel.mutate()}
						disabled={selected.length === 0 || cancel.isPending}
					>
						{cancel.isPending ? "取消中…" : `取消选中（${selected.length}）`}
					</button>
					{report ? (
						<span className="muted">
							已取消 {report.ok_count} · 失败 {report.failed_count}
						</span>
					) : null}
				</div>

				{cancel.error instanceof Error ? (
					<p className="form-error">{cancel.error.message}</p>
				) : null}
				{jobs.isLoading ? <p className="muted">加载中…</p> : null}
				{!jobs.isLoading && visible.length === 0 ? (
					<p className="muted">没有该状态的作业</p>
				) : null}

				{[...groups.entries()].map(([projectId, list]) => (
					<QueueProjectGroup
						key={projectId}
						name={names.get(projectId) ?? projectId}
						list={list}
						selected={selected}
						onToggle={toggle}
					/>
				))}
			</section>
		</main>
	);
}

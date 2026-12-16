import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";

import { jobsApi } from "../../shared/api/jobs";
import { projectsApi } from "../../shared/api/projects";
import type { Job } from "../../shared/api/types";
import { activePolling } from "../../shared/query";

export function useAllJobsQuery(queryKey: unknown[]) {
	return useQuery({
		queryKey,
		queryFn: () => jobsApi.list(undefined, 100),
		refetchInterval: activePolling<Job>(3000),
	});
}

export function useProjectNames() {
	const projects = useQuery({
		queryKey: ["projects"],
		queryFn: () => projectsApi.list(100),
	});
	const names = useMemo(() => {
		const map = new Map<string, string>();
		for (const project of projects.data?.data ?? []) {
			map.set(project.id, project.name);
		}
		return map;
	}, [projects.data]);
	return { projects, names };
}

export function groupJobsByProject(visible: Job[]) {
	const groups = new Map<string, Job[]>();
	for (const job of visible) {
		const list = groups.get(job.project_id) ?? [];
		list.push(job);
		groups.set(job.project_id, list);
	}
	return groups;
}

export function summarizeJob(value: unknown): string {
	if (value && typeof value === "object" && "prompt" in value) {
		const prompt = (value as { prompt?: unknown }).prompt;
		if (typeof prompt === "string" && prompt.trim()) return prompt;
	}
	return JSON.stringify(value);
}

export function JobSummaryFields({
	job,
	time,
}: {
	job: Job;
	time: string;
}) {
	return (
		<>
			<span className={`state ${job.state}`}>{job.state}</span>
			<span className="job-kind">{job.kind}</span>
			<span className="job-input">{summarizeJob(job.input)}</span>
			<span className="job-time">{time}</span>
		</>
	);
}

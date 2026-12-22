import type { QueryClient } from "@tanstack/react-query";
import type { MutableRefObject } from "react";
import { useEffect } from "react";
import { branchesApi } from "../../shared/api/branches";
import { timelineApi } from "../../shared/api/timeline";

import type {
	Asset,
	ClipTransform,
	TimelineClip,
	TimelineDoc,
	TimelineTrack,
} from "../../shared/api/types";
import { must } from "../../shared/must";

export const DEFAULT_CLIP_MS = 3000;
export const DEFAULT_TRANSITION_MS = 300;

export const DEFAULT_TRANSFORM: ClipTransform = {
	x: 0,
	y: 0,
	scale: 0.5,
	opacity: 1,
};

export type ResolvedTransform = {
	x: number;
	y: number;
	scale: number;
	opacity: number;
};

export function trackFor(
	doc: TimelineDoc,
	kind: TimelineTrack["kind"],
): TimelineTrack {
	const existing = doc.tracks.find((track) => track.kind === kind);
	if (existing) return existing;
	const track: TimelineTrack = {
		id: kind === "video" ? "v1" : kind === "audio" ? "a1" : "t1",
		kind,
		clips: [],
		muted: false,
		locked: false,
		hidden: false,
	};
	doc.tracks.push(track);
	return track;
}

export function videoTracksOf(doc: TimelineDoc | null): TimelineTrack[] {
	return doc?.tracks.filter((track) => track.kind === "video") ?? [];
}

export function transformOf(clip: TimelineClip): ResolvedTransform {
	return {
		x: clip.transform?.x ?? 0,
		y: clip.transform?.y ?? 0,
		scale: clip.transform?.scale ?? 1,
		opacity: clip.transform?.opacity ?? 1,
	};
}

export function endOf(track: TimelineTrack): number {
	return track.clips.reduce(
		(max, clip) => Math.max(max, clip.start_ms + clip.duration_ms),
		0,
	);
}

export function newTimelineClip(
	asset: Asset,
	startMs: number,
	overlay: boolean,
) {
	const base = {
		id: `clip_${crypto.randomUUID()}`,
		asset_id: asset.id,
		start_ms: startMs,
		duration_ms: DEFAULT_CLIP_MS,
		label: asset.rel_path.split("/").pop() ?? asset.rel_path,
	};
	return overlay ? { ...base, transform: { ...DEFAULT_TRANSFORM } } : base;
}

export function saveTimelineDoc(
	projectId: string,
	branchId: string,
	doc: TimelineDoc,
	revision: number,
) {
	return timelineApi.save(projectId, branchId, doc, revision);
}

export function switchTimelineBranch(projectId: string, target: string) {
	return branchesApi.setCurrent(projectId, target);
}

export function createTimelineBranch(
	projectId: string,
	name: string,
	parentBranchId?: string,
) {
	return branchesApi.create(projectId, {
		name: name.trim(),
		parent_branch_id: parentBranchId,
		copy_timeline: true,
	});
}

export function invalidateSavedTimeline(
	queryClient: QueryClient,
	projectId: string,
	branchId: string,
) {
	void queryClient.invalidateQueries({
		queryKey: ["timeline", projectId, branchId],
	});
	void queryClient.invalidateQueries({
		queryKey: ["export-check", projectId],
	});
}

export function invalidateAfterBranchSwitch(
	queryClient: QueryClient,
	projectId: string,
) {
	void queryClient.invalidateQueries({ queryKey: ["branches", projectId] });
	void queryClient.invalidateQueries({ queryKey: ["timeline", projectId] });
}

export function invalidateBranchList(
	queryClient: QueryClient,
	projectId: string,
) {
	void queryClient.invalidateQueries({ queryKey: ["branches", projectId] });
}

export function TrackSelectOptions({
	baseValue,
	tracks,
}: {
	baseValue: string;
	tracks: TimelineTrack[];
}) {
	return (
		<>
			<option value={baseValue}>主轨</option>
			{tracks.slice(1).map((track, index) => (
				<option key={track.id} value={track.id}>
					叠加轨 {index + 1}
				</option>
			))}
		</>
	);
}

export function TransitionOptions() {
	return (
		<>
			<option value="cut">硬切</option>
			<option value="fade">淡入淡出</option>
			<option value="dissolve">叠化</option>
		</>
	);
}

export function requireProjectId(projectId: string | null): string {
	return must(projectId);
}

export function syncServerTimelineDoc({
	serverDoc,
	docRef,
	lastServerDocRef,
	setDoc,
}: {
	serverDoc: TimelineDoc;
	docRef: MutableRefObject<TimelineDoc | null>;
	lastServerDocRef: MutableRefObject<TimelineDoc | null>;
	setDoc: (doc: TimelineDoc | null) => void;
}) {
	const current = docRef.current;
	const previousServer = lastServerDocRef.current;
	const untouched =
		!current ||
		(previousServer !== null &&
			JSON.stringify(current) === JSON.stringify(previousServer));
	if (untouched) {
		docRef.current = serverDoc;
		setDoc(serverDoc);
	}
	lastServerDocRef.current = serverDoc;
}

export function applyTimelineSaveResult<
	TResult extends { data: { doc: TimelineDoc } },
>({
	projectId,
	branchId,
	queryClient,
	result,
	context,
	docRef,
	setDoc,
	cloneSaved,
}: {
	projectId: string | null;
	branchId: string | undefined;
	queryClient: QueryClient;
	result: TResult;
	context: { doc?: TimelineDoc | null; branchId?: string } | undefined;
	docRef: MutableRefObject<TimelineDoc | null>;
	setDoc: (doc: TimelineDoc | null) => void;
	cloneSaved?: (doc: TimelineDoc) => TimelineDoc;
}) {
	if (projectId && context?.branchId) {
		queryClient.setQueryData(["timeline", projectId, context.branchId], result);
		void queryClient.invalidateQueries({
			queryKey: ["export-check", projectId],
		});
	}
	const latest = docRef.current;
	const previousDoc = context?.doc;
	if (
		context?.branchId === branchId &&
		latest &&
		previousDoc &&
		JSON.stringify(latest) === JSON.stringify(previousDoc)
	) {
		const saved = cloneSaved ? cloneSaved(result.data.doc) : result.data.doc;
		docRef.current = saved;
		setDoc(saved);
	}
}

export function useTimelineAutosave({
	doc,
	branchId,
	hasServerDoc,
	dirty,
	savePending,
	failedSaveSignature,
	saveSignature,
	saveNow,
	setFailedSaveSignature,
}: {
	doc: TimelineDoc | null;
	branchId: string | undefined;
	hasServerDoc: boolean;
	dirty: boolean;
	savePending: boolean;
	failedSaveSignature: string | null;
	saveSignature: string;
	saveNow: (
		variables: undefined,
		options: {
			onSuccess: () => void;
			onError: () => void;
		},
	) => void;
	setFailedSaveSignature: (signature: string | null) => void;
}) {
	useEffect(() => {
		if (
			!doc ||
			!branchId ||
			!hasServerDoc ||
			!dirty ||
			savePending ||
			failedSaveSignature === saveSignature
		) {
			return;
		}
		const timer = window.setTimeout(() => {
			saveNow(undefined, {
				onSuccess: () => setFailedSaveSignature(null),
				onError: () => setFailedSaveSignature(saveSignature),
			});
		}, 700);
		return () => window.clearTimeout(timer);
	}, [
		branchId,
		doc,
		dirty,
		failedSaveSignature,
		hasServerDoc,
		saveSignature,
		saveNow,
		savePending,
		setFailedSaveSignature,
	]);
}
